use laravel::config::{Config, Env};
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;

use crate::auth::LdapUsers;
use crate::config::LdapConfig;
use crate::connection::{Handle, Ldap};
use crate::{active_directory, openldap};

/// Connects your application to its directories.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_ldap::LdapServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(LdapServiceProvider);
/// });
/// # let _ = app;
/// ```
///
/// It reads the `LDAP_*` variables into [`LdapConfig`], binds the [`Ldap`] connections in the
/// container, makes the [`LdapUsers`] providers for the OpenLDAP and Active Directory users,
/// and adds the `ldap:test` and `ldap:rootdse` commands. Nothing connects until it is used.
#[derive(Debug, Clone, Copy, Default)]
pub struct LdapServiceProvider;

impl ServiceProvider for LdapServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(LdapConfig::from_env(env));
        config.set(Handle::default());
    }

    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));

        let ldap = {
            let config = app.config();
            let ldap = Ldap::new(config.section::<LdapConfig>().clone());
            config.section::<Handle>().set(ldap.clone());
            ldap
        };
        ldap.remember();

        app.instance(ldap);
        app.instance(LdapUsers::<openldap::User>::new());
        app.instance(LdapUsers::<active_directory::User>::new());
    }
}
