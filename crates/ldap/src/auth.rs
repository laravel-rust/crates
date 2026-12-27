//! Signing users in against the directory.

use std::fmt;
use std::future::{Future, IntoFuture};
use std::marker::PhantomData;
use std::pin::Pin;

use futures_util::TryStreamExt;
use laravel::auth::{Auth, Authenticatable, UserProvider};
use laravel::hash::{Password, PasswordHash};
use laravel::validation::InvalidInput;

use crate::config::AuthConfig;
use crate::connection::{BindFailure, Ldap};
use crate::entry::Entry;
use crate::error::Error;
use crate::model::Model;
use crate::query::Query;
use crate::{active_directory, openldap};

/// What a failed sign-in says, as Laravel's own `attempt` does. Like Laravel's, it is said in the
/// current language when the application's translations have it.
const FAILED: &str = "These credentials do not match our records.";

/// A user type that signs in against the directory.
///
/// For *plain* LDAP authentication, the signed-in user is the directory entry itself: the
/// crate implements this trait for [`openldap::User`] and [`active_directory::User`]. To keep
/// your users in your database instead, implement it for your own user type: `from_ldap`
/// receives the directory's user after their password was accepted, and returns your user,
/// created or brought up to date. See the README's *Synchronizing users to your database*.
pub trait LdapAuthenticatable: Authenticatable {
    /// The kind of directory entry users sign in as.
    type Model: Model;

    /// The application's user for a directory user who signed in, or who is being imported.
    /// `password` is the password the user signed in with, and `None` when importing. Return
    /// `None` to turn the user away.
    fn from_ldap(
        user: Self::Model,
        password: Option<&Password>,
    ) -> impl Future<Output = laravel::Result<Option<Self>>> + Send;
}

macro_rules! plain_users {
    ($($model:ty),*) => {
        $(
            /// The directory user is the signed-in user. Its ID is its GUID.
            impl Authenticatable for $model {
                type Id = String;

                fn auth_id(&self) -> String {
                    self.guid().unwrap_or_else(|| self.dn().to_owned())
                }

                fn auth_password(&self) -> Option<&PasswordHash> {
                    None
                }

                fn remember_token(&self) -> Option<&str> {
                    None
                }
            }

            impl LdapAuthenticatable for $model {
                type Model = Self;

                async fn from_ldap(user: Self, _password: Option<&Password>) -> laravel::Result<Option<Self>> {
                    Ok(Some(user))
                }
            }
        )*
    };
}

plain_users!(openldap::User, active_directory::User);

/// The user provider for users who are directory entries, for Laravel's session guard.
///
/// Register the guard with it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_ldap::LdapUsers;
/// use laravel_ldap::openldap::User;
///
/// Application::configure().with_auth(|auth, _| {
///     auth.session::<LdapUsers<User>>();
/// });
/// ```
///
/// The session keeps the user's GUID, and the provider reads the user from the directory on
/// every request that asks for them, through the sign-in scopes: a user who was deleted, or
/// no longer matches the scopes, is signed out. Passwords are the directory's, so
/// `Auth::update_password` fails, and *remember me* has nowhere to keep its token and does
/// nothing.
///
/// [`LdapServiceProvider`](crate::LdapServiceProvider) makes the provider for
/// [`openldap::User`] and [`active_directory::User`]. For a model of your own, bind one in
/// `with_services`: `app.instance(LdapUsers::<Staff>::new())`.
pub struct LdapUsers<M>(PhantomData<fn() -> M>);

impl<M> LdapUsers<M> {
    /// The provider for users of model `M`.
    #[must_use]
    pub const fn new() -> Self {
        Self(PhantomData)
    }
}

impl<M> Default for LdapUsers<M> {
    fn default() -> Self {
        Self::new()
    }
}

impl<M> fmt::Debug for LdapUsers<M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("LdapUsers")
            .field(&std::any::type_name::<M>())
            .finish()
    }
}

impl<M> UserProvider for LdapUsers<M>
where
    M: Model + Authenticatable<Id = String>,
{
    type User = M;

    async fn find(&self, id: &String) -> laravel::Result<Option<M>> {
        let ldap = current()?;
        let query = scoped::<M>(&ldap.config().auth);

        // A user without a GUID signed in with their DN.
        Ok(if id.contains('=') {
            query.find(id).await?
        } else {
            query.find_by_guid(id).await?
        })
    }

    async fn find_for_login(&self, login: &str) -> laravel::Result<Option<M>> {
        let ldap = current()?;
        let settings = &ldap.config().auth;

        Ok(scoped::<M>(settings)
            .find_by(&settings.login_attribute, login)
            .await?)
    }

    async fn update_password(&self, _user: &M, _password: &PasswordHash) -> laravel::Result<()> {
        Err(laravel::Error::msg(
            "LDAP users' passwords are kept by the directory: change them with the model's \
             `change_password` or `set_password`",
        ))
    }

    /// The directory has nowhere to keep remember tokens, so they are dropped.
    async fn update_remember_token(&self, _user: &M, _token: &str) -> laravel::Result<()> {
        Ok(())
    }
}

fn current() -> Result<Ldap, Error> {
    Ldap::current().ok_or(Error::NotRegistered)
}

/// The query that finds users who may sign in: the model's, narrowed by the scopes.
fn scoped<M: Model>(settings: &AuthConfig) -> Query<M> {
    settings
        .scopes
        .iter()
        .fold(M::query().cast::<Entry>(), |query, scope| scope(query))
        .cast()
}

/// Why a sign-in was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Refusal {
    /// No user has this login.
    Unknown,
    /// The directory refused the password.
    Password(BindFailure),
    /// A rule turned the user away.
    Rejected,
    /// `from_ldap` turned the user away.
    Refused,
}

/// Check a login and a password against the directory, without signing the user in: find the
/// user by the login attribute, bind as them with the password, and run the sign-in rules.
/// Returns the application's user, or `None` when the login, the password or a rule says no.
///
/// ```no_run
/// use laravel::auth::Auth;
/// use laravel::hash::Password;
/// use laravel_ldap::openldap::User;
///
/// # async fn example(auth: Auth<User>, password: Password) -> laravel::Result<()> {
/// if let Some(user) = laravel_ldap::validate(&auth, "jdoe@example.com", &password).await? {
///     tracing::info!(dn = user.dn(), "the password is right");
/// }
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// Fails when the directory can't be reached or answers with an error, and with the errors of
/// the rules and of `from_ldap`.
pub async fn validate<U: LdapAuthenticatable>(
    _auth: &Auth<U>,
    login: &str,
    password: &Password,
) -> laravel::Result<Option<U>> {
    Ok(check::<U>(login, password).await?.ok())
}

async fn check<U: LdapAuthenticatable>(
    login: &str,
    password: &Password,
) -> laravel::Result<Result<U, Refusal>> {
    let ldap = current()?;
    let settings = &ldap.config().auth;
    let logging = ldap.config().logging;
    let log = |outcome: &str| {
        if logging {
            tracing::info!(login, outcome, "LDAP sign-in");
        }
    };

    if login.trim().is_empty() || password.as_str().is_empty() {
        log("refused: empty login or password");
        return Ok(Err(Refusal::Unknown));
    }

    let Some(user) = scoped::<U::Model>(settings)
        .find_by(&settings.login_attribute, login.trim())
        .await?
    else {
        log("refused: no such user");
        return Ok(Err(Refusal::Unknown));
    };

    let connection = user.entry().connection()?;
    if let Err(failure) = connection
        .bind_as(user.entry().dn(), password.as_str())
        .await?
    {
        log("refused: wrong password");
        return Ok(Err(Refusal::Password(failure)));
    }

    for rule in &settings.rules {
        if !rule(user.entry().clone()).await? {
            log("refused by a rule");
            return Ok(Err(Refusal::Rejected));
        }
    }

    let dn = user.entry().dn().to_owned();
    match U::from_ldap(user, Some(password)).await? {
        Some(user) => {
            if logging {
                tracing::info!(login, dn, outcome = "signed in", "LDAP sign-in");
            }
            Ok(Ok(user))
        }
        None => {
            log("refused by from_ldap");
            Ok(Err(Refusal::Refused))
        }
    }
}

/// Sign a user in against the directory: check their login and password as [`validate`]
/// does, then log them in with Laravel's session guard. Returns the user.
///
/// ```no_run
/// use laravel::auth::Auth;
/// use laravel::hash::Password;
/// use laravel::prelude::*;
/// use laravel_ldap::openldap::User;
///
/// #[laravel::input]
/// #[validate(anyone)]
/// pub struct Login {
///     #[validate(required)]
///     email: String,
///     #[validate(required)]
///     password: Password,
///     #[serde(default)]
///     remember: bool,
/// }
///
/// pub async fn login(auth: Auth<User>, form: Valid<Login>) -> laravel::Result<Redirect> {
///     laravel_ldap::attempt(&auth, &form.email, &form.password).await?;
///
///     Ok(Redirect::to("/dashboard"))
/// }
/// ```
///
/// When the login, the password or a rule says no, it fails with the validation error that
/// Laravel's own `attempt` gives: "These credentials do not match our records." on the login
/// field, which sends a browser back to the form and gives a JSON client a `422`. The message
/// is translated as Laravel's is, by a `lang` file that has the English text as its key.
///
/// A user who turned on Laravel's two-factor authentication isn't signed in yet when the
/// directory accepts the password: the attempt fails with Laravel's `TwoFactorRequired`, which
/// `?` turns into the redirect to your challenge page, as with Laravel's own `attempt`. Only a
/// user type kept in your database can have a second factor.
///
/// Laravel's `attempt` also counts the attempts of each login and allows five a minute. This
/// one doesn't count them: limit your login route, as the README shows.
pub fn attempt<'a, U: LdapAuthenticatable>(
    auth: &'a Auth<U>,
    login: &'a str,
    password: &'a Password,
) -> PendingAttempt<'a, U> {
    PendingAttempt {
        auth,
        login,
        password,
        remember: false,
        fallback: false,
    }
}

/// A sign-in to run. Await it.
#[must_use = "nobody is signed in until it is awaited"]
pub struct PendingAttempt<'a, U: Authenticatable> {
    auth: &'a Auth<U>,
    login: &'a str,
    password: &'a Password,
    remember: bool,
    fallback: bool,
}

impl<U: Authenticatable> fmt::Debug for PendingAttempt<'_, U> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PendingAttempt")
            .field("login", &self.login)
            .field("remember", &self.remember)
            .field("fallback", &self.fallback)
            .finish_non_exhaustive()
    }
}

impl<U: Authenticatable> PendingAttempt<'_, U> {
    /// Keep the user signed in with a cookie, as Laravel's `remember` does. It only lasts for
    /// users kept in your database: a user type that is a directory entry has nowhere to keep
    /// the cookie's token.
    pub fn remember(mut self, remember: bool) -> Self {
        self.remember = remember;
        self
    }

    /// When the directory can't be reached, check the password against the user's password
    /// hash in your database instead, with Laravel's own `attempt`. It needs a user type kept
    /// in your database whose password hash `from_ldap` stores.
    pub fn fallback(mut self, fallback: bool) -> Self {
        self.fallback = fallback;
        self
    }
}

impl<'a, U: LdapAuthenticatable> IntoFuture for PendingAttempt<'a, U> {
    type Output = laravel::Result<U>;
    type IntoFuture = Pin<Box<dyn Future<Output = laravel::Result<U>> + Send + 'a>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let checked = match check::<U>(self.login, self.password).await {
                Err(error) if self.fallback && unreachable(&error) => {
                    tracing::warn!(%error, "LDAP can't be reached: signing in with the stored password");
                    return self
                        .auth
                        .attempt(self.login, self.password)
                        .remember(self.remember)
                        .await;
                }
                checked => checked?,
            };

            match checked {
                Ok(user) => {
                    // As Laravel's own `attempt` does since Laravel Rust 0.6: a user who turned on
                    // two-factor authentication is asked for their code before they are signed in.
                    self.auth
                        .login(&user)
                        .with_two_factor()
                        .remember(self.remember)
                        .await?;
                    Ok(user)
                }
                Err(refusal) => {
                    let ldap = current()?;
                    let settings = &ldap.config().auth;
                    let field = settings.login_field.as_deref().unwrap_or(U::LOGIN_FIELD);
                    let message = match &refusal {
                        Refusal::Password(failure) if settings.explain_failures => {
                            explanation(&failure.message).unwrap_or(FAILED)
                        }
                        _ => FAILED,
                    };

                    Err(InvalidInput::new()
                        .with(field, laravel::lang::get!(message))
                        .into())
                }
            }
        })
    }
}

fn unreachable(error: &laravel::Error) -> bool {
    error
        .downcast_ref::<Error>()
        .is_some_and(Error::is_unreachable)
}

/// What Active Directory's diagnostic message says about a refused bind, other than a wrong
/// password: its `data` code, such as `data 532` for an expired password.
fn explanation(diagnostic: &str) -> Option<&'static str> {
    let code = diagnostic
        .split("data ")
        .nth(1)?
        .split(|character: char| !character.is_ascii_hexdigit())
        .next()?
        .to_lowercase();

    Some(match code.as_str() {
        "525" => "User not found.",
        "530" => "Not permitted to logon at this time.",
        "531" => "Not permitted to logon at this workstation.",
        "532" => "Your password has expired.",
        "533" => "Your account is disabled.",
        "701" => "Your account has expired.",
        "773" => "You must reset your password before logging in.",
        "775" => "Your account is locked.",
        _ => return None,
    })
}

/// Bring every directory user the sign-in scopes find into your application, through
/// `from_ldap` without a password, as the PHP package's `ldap:import` does. Returns how many
/// users `from_ldap` kept. Users are read a page at a time.
///
/// ```no_run
/// # mod models { pub type User = laravel_ldap::openldap::User; }
/// use laravel::console::{Console, command};
///
/// use crate::models::User;
///
/// /// Import the directory's users into the database.
/// #[command("ldap:import")]
/// pub async fn import(console: &mut Console) -> laravel::Result<()> {
///     let imported = laravel_ldap::import::<User>().await?;
///     console.success(format!("Imported {imported} users."));
///
///     Ok(())
/// }
/// # fn main() {}
/// ```
///
/// # Errors
///
/// Fails when the directory can't be searched, and with the first error of `from_ldap`.
pub async fn import<U: LdapAuthenticatable>() -> laravel::Result<usize> {
    let ldap = current()?;
    let mut imported = 0;

    let mut pages = scoped::<U::Model>(&ldap.config().auth).chunk(500);
    while let Some(users) = pages.try_next().await? {
        for user in users {
            if U::from_ldap(user, None).await?.is_some() {
                imported += 1;
            }
        }
    }

    Ok(imported)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_directory_explains_why_it_refused() {
        let diagnostic = "80090308: LdapErr: DSID-0C09044E, comment: AcceptSecurityContext error, data 532, v4563";

        assert_eq!(explanation(diagnostic), Some("Your password has expired."));
        assert_eq!(
            explanation(
                "80090308: LdapErr: DSID-0C09044E, comment: AcceptSecurityContext error, data 775, v4563"
            ),
            Some("Your account is locked.")
        );
        // A wrong password says nothing more.
        assert_eq!(
            explanation(
                "80090308: LdapErr: DSID-0C09044E, comment: AcceptSecurityContext error, data 52e, v4563"
            ),
            None
        );
        assert_eq!(explanation("invalid credentials"), None);
    }
}
