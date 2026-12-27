# SAML single sign-on for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-saml.svg)](https://crates.io/crates/laravel-saml)
[![Documentation](https://docs.rs/laravel-saml/badge.svg)](https://docs.rs/laravel-saml)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Log users in to a [Laravel Rust](https://laravel.com/rust) application through SAML 2.0 identity providers, such as Okta, Microsoft Entra ID, AD FS, Google Workspace, Keycloak, Shibboleth or SimpleSAMLphp. The application is the service provider: it sends users to the identity provider, checks the signed answer that comes back, and dispatches an event. Your listener finds or creates your own user and logs them in:

```rust,no_run
# use laravel::auth::{Authenticatable, RememberToken};
# use laravel::hash::PasswordHash;
# #[derive(Clone, Authenticatable)]
# pub struct User { id: i64, password: Option<PasswordHash>, remember_token: Option<RememberToken> }
# async fn find_or_create(_: &laravel_saml::SamlUser) -> laravel::Result<User> { todo!() }
use laravel::event::{Event, listener};
use laravel_saml::SamlLogin;

#[listener]
pub async fn log_in(event: Event<SamlLogin>) -> laravel::Result<()> {
    let user = find_or_create(&event.user).await?;
    event.auth::<User>().await?.login(&user).await?;

    Ok(())
}
```

Several identity providers can be set up at once, each with its own routes and keys. Logins and logouts work with the HTTP-Redirect and HTTP-POST bindings, signed or not, with encrypted assertions and NameIDs, logins started at the identity provider when you allow them, and single logout in both directions.

It is the Laravel Rust counterpart of [aacotroneo/laravel-saml2](https://github.com/aacotroneo/laravel-saml2) for PHP, which is built on [onelogin/php-saml](https://github.com/SAML-Toolkits/php-saml), and reads the same `SAML2_<IDP>_*` variables. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what, and what is different.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
    - [One identity provider](#one-identity-provider)
    - [Several identity providers](#several-identity-providers)
    - [Reading the identity provider's metadata](#reading-the-identity-providers-metadata)
    - [Your certificate and private key](#your-certificate-and-private-key)
    - [Signing and encryption](#signing-and-encryption)
    - [All variables](#all-variables)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [Logging users in](#logging-users-in)
    - [Sending users to the identity provider](#sending-users-to-the-identity-provider)
    - [What the identity provider tells you](#what-the-identity-provider-tells-you)
    - [Logging out](#logging-out)
    - [When a login fails](#when-a-login-fails)
    - [Logins that start at the identity provider](#logins-that-start-at-the-identity-provider)
    - [The routes](#the-routes)
    - [How responses are checked](#how-responses-are-checked)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-saml@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later
- An identity provider that speaks SAML 2.0, and a user model with the session guard, which needs one of Laravel Rust's database features, such as `database-postgres`, which new applications have
- The `web` middleware group with its session, as new applications have it, and the session cookie's `SameSite` left at `lax` (the default)
- When more than one process serves the application, a cache store they share, such as `CACHE_STORE=database` (new applications use it) or `redis`. The routes keep their state in the cache: the IDs of assertions and logout requests already used, and each client's count of requests to the routes

The XML signatures and encryption are done in Rust, so no system library (libxml2, xmlsec1, OpenSSL) is needed. See [Development](#development).

## Installation

Add the crate to your application:

```shell
cargo add laravel-saml
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_saml::SamlServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(SamlServiceProvider);
        })
}
```

The provider reads the `SAML2_*` variables, and then:

- reads each identity provider's certificates, your key and certificate, and its metadata file if you give one, and stops the application from starting when the settings can't work, saying what is wrong
- adds the [routes](#the-routes) `metadata`, `login`, `logout`, `acs` and `sls` under `/saml2/{idp}`
- dispatches [`SamlLogin`] when a user comes back logged in, and [`SamlLogout`] when they log out

## Configuration

### One identity provider

Give the identity provider a name, which goes in the URLs, and add its details to your `.env` file. With the name `okta`, the variables start with `SAML2_OKTA_`:

```ini
SAML2_IDPS=okta

SAML2_OKTA_IDP_ENTITYID=http://www.okta.com/exk1a2b3c4d5e6f7g8h9
SAML2_OKTA_IDP_SSO_URL=https://example.okta.com/app/example_app/exk1a2b3c4d5e6f7g8h9/sso/saml
SAML2_OKTA_IDP_SL_URL=https://example.okta.com/app/example_app/exk1a2b3c4d5e6f7g8h9/slo/saml
SAML2_OKTA_IDP_X509="-----BEGIN CERTIFICATE-----
MIIDqDCCApCgAwIBAgIGAY...
-----END CERTIFICATE-----"
```

The identity provider shows its entity ID, single sign-on URL, single logout URL and signing certificate when you add the application there. A certificate (or a key) may be PEM in double quotes, as above, a base64 body on one line, or a file: `file://storage/saml/okta.crt`, relative to your application's directory, or an absolute path.

The identity provider in turn needs to know the application. With `APP_URL=https://example.com`, give it:

| What the identity provider asks for | Value |
| --- | --- |
| Entity ID, audience, or SP issuer | `https://example.com/saml2/okta/metadata` |
| Assertion consumer service (ACS) URL, single sign-on URL, or reply URL | `https://example.com/saml2/okta/acs`, HTTP-POST |
| Single logout URL | `https://example.com/saml2/okta/sls`, HTTP-Redirect |
| Metadata URL, if it can read one | `https://example.com/saml2/okta/metadata` |
| Name ID format | Persistent, unless you set `SAML2_OKTA_SP_NAMEID_FORMAT` |

These URLs are built from `APP_URL`, so it must be the address users' browsers see, `https` included, also behind a proxy.

### Several identity providers

List them, and give each its own variables:

```ini
SAML2_IDPS=okta,entra

SAML2_OKTA_IDP_ENTITYID=http://www.okta.com/exk1a2b3c4d5e6f7g8h9
SAML2_OKTA_IDP_SSO_URL=https://example.okta.com/app/example_app/exk1a2b3c4d5e6f7g8h9/sso/saml
SAML2_OKTA_IDP_X509=file://storage/saml/okta.crt

SAML2_ENTRA_IDP_ENTITYID=https://sts.windows.net/00000000-0000-0000-0000-000000000000/
SAML2_ENTRA_IDP_SSO_URL=https://login.microsoftonline.com/00000000-0000-0000-0000-000000000000/saml2
SAML2_ENTRA_IDP_X509=file://storage/saml/entra.cer
```

A name may hold letters, digits, `-` and `_`. Its variables use it in capitals with `-` turned into `_`: `my-idp` reads `SAML2_MY_IDP_*`.

### Reading the identity provider's metadata

Instead of the entity ID, URLs and certificates, you may point at the identity provider's metadata file. Download it from the identity provider and keep it with your application:

```ini
SAML2_OKTA_IDP_METADATA=file://storage/saml/okta-metadata.xml
```

The file gives the entity ID, the single sign-on and logout URLs (HTTP-Redirect when the identity provider offers it, HTTP-POST otherwise) and every signing and encryption certificate, so a certificate rollover announced in the metadata is followed once you replace the file. `SAML2_OKTA_IDP_*` variables you also set win over the file. When the file describes several identity providers, `SAML2_OKTA_IDP_METADATA_ENTITYID` picks one. The file is read when the application starts; it is never fetched over the network.

### Your certificate and private key

The application needs its own key pair to sign its requests or to decrypt what the identity provider encrypts for it. Without one, logins still work as long as the identity provider signs its answers, which is checked with the identity provider's certificate.

Make a key and a certificate that lasts ten years:

```shell
mkdir -p storage/saml
openssl req -x509 -newkey rsa:3072 -sha256 -days 3650 -nodes \
    -keyout storage/saml/sp.key -out storage/saml/sp.crt -subj "/CN=example.com"
```

```ini
SAML2_OKTA_SP_X509=file://storage/saml/sp.crt
SAML2_OKTA_SP_PRIVATEKEY=file://storage/saml/sp.key
```

The certificate is published in the metadata. Keys are RSA of at least 2048 bits, PKCS #8 (`BEGIN PRIVATE KEY`) or PKCS #1 (`BEGIN RSA PRIVATE KEY`), without a passphrase. Keep the key out of version control: add `/storage/saml/*.key` to `.gitignore`.

To replace the certificate without breaking logins, publish the next one first with `SAML2_OKTA_SP_X509_NEW`. Once the identity provider has read the metadata with both, swap the key and certificate and remove `SAML2_OKTA_SP_X509_NEW`.

### Signing and encryption

By default the application sends unsigned requests, accepts an answer when the identity provider signed the response, the assertion in it, or both, and requires the identity provider's logout requests to be signed, as SAML's profiles say they must be. To require more, or to sign what the application sends:

```ini
# The identity provider must sign the assertion itself.
SAML2_OKTA_WANT_ASSERTIONS_SIGNED=true
# The identity provider must encrypt the assertion for the application's key.
SAML2_OKTA_WANT_ASSERTIONS_ENCRYPTED=true
# Sign the login and logout requests, for identity providers that check them.
SAML2_OKTA_AUTHN_REQUESTS_SIGNED=true
SAML2_OKTA_LOGOUT_REQUEST_SIGNED=true
SAML2_OKTA_LOGOUT_RESPONSE_SIGNED=true
```

Signatures use RSA with SHA-256 unless you set `SAML2_OKTA_SIGNATURE_ALGORITHM` and `SAML2_OKTA_DIGEST_ALGORITHM`. SHA-1, in signatures, digests and certificate fingerprints, is refused unless you set `SAML2_OKTA_ALLOW_SHA1=true` for an identity provider that can't do better.

Encrypted assertions and NameIDs are decrypted with the application's private key. The key itself must be encrypted with RSA-OAEP; RSA PKCS #1 v1.5 (`rsa-1_5`) is refused. The content must be encrypted with AES-GCM. AES-CBC and Triple DES don't detect changes to the ciphertext, and how long a changed one takes to refuse can tell an attacker what it holds, so they are refused unless you set `SAML2_OKTA_ALLOW_CBC_ENCRYPTION=true`, and even then they are only decrypted inside a response whose own signature covers them. SimpleSAMLphp encrypts with AES-128-CBC and pysaml2 with Triple DES: for them, allow CBC and have them sign the whole response (`saml20.sign.response` in SimpleSAMLphp, `sign_response` in pysaml2). A NameID encrypted with CBC in a logout request is likewise only read from a signed logout request. When nothing signed the encrypted assertion from outside, every failure inside it is reported as `decryption_failed`; the debug log has the details.

### All variables

Variables for every identity provider:

| Variable | Default | What it sets |
| --- | --- | --- |
| `SAML2_IDPS` | *none* | The names of the identity providers, separated by commas |
| `SAML2_USE_ROUTES` | `true` | Whether the provider adds [the routes](#the-routes) |
| `SAML2_ROUTES_PREFIX` | `/saml2` | The path the routes are under. Empty puts them at `/{idp}/...` |
| `SAML2_LOGIN_ROUTE` | `/` | Where users go after logging in, when they didn't ask for a page |
| `SAML2_LOGOUT_ROUTE` | `/` | Where users go after logging out, when they didn't ask for a page |
| `SAML2_ERROR_ROUTE` | `/` | Where users go when a login or logout fails, with [the reason](#when-a-login-fails) flashed |
| `SAML2_RAW_ASSERTION` | `false` | Whether the login event carries the response's and the assertion's XML |
| `SAML2_REQUEST_LIFETIME` | `3600` | How many seconds a login or logout request waits for the identity provider's answer |
| `SAML2_CONTACT_TECHNICAL_NAME`, `SAML2_CONTACT_TECHNICAL_EMAIL` | *none* | A technical contact published in the metadata. `SUPPORT`, `ADMINISTRATIVE`, `BILLING` and `OTHER` work the same way |
| `SAML2_ORGANIZATION_NAME`, `SAML2_ORGANIZATION_DISPLAYNAME`, `SAML2_ORGANIZATION_URL` | *none* | The organization published in the metadata. Its display name is the login request's `ProviderName` |
| `SAML2_ORGANIZATION_LANG` | `en-US` | The language of the organization's names in the metadata |
| `SAML2_ROUTES_THROTTLE` | `600` | How many requests a minute each client (an IPv4 address, an IPv6 `/64` network, or a logged-in user) may make to each kind of route. See [the routes](#the-routes). `0` turns the limits off, for when your own middleware limits them |
| `SAML2_MAX_MESSAGE_SIZE` | `524288` | The largest message accepted from an identity provider, in bytes of XML once decoded. 512 KiB holds about 5,000 group names as SimpleSAMLphp writes them, or 2,500 as Okta and Shibboleth do. Above about 1.4 MiB, also raise the framework's 2 MB body limit for the routes (see [How responses are checked](#how-responses-are-checked)) |
| `SAML2_MAX_MESSAGE_NODES` | `20000` | The most XML nodes (elements, text, comments) such a message may have |
| `SAML2_MAX_CONCURRENT_CHECKS` | *the number of CPUs* | How many messages from identity providers are checked at once. The others wait their turn |

Variables of one identity provider, shown for the name `okta`. The contact and organization variables above may also be set per identity provider, as `SAML2_OKTA_CONTACT_TECHNICAL_NAME` and `SAML2_OKTA_ORGANIZATION_NAME`.

| Variable | Default | What it sets |
| --- | --- | --- |
| `SAML2_OKTA_IDP_ENTITYID` | *from the metadata file* | The identity provider's entity ID, which its answers must be issued by |
| `SAML2_OKTA_IDP_SSO_URL` | *from the metadata file* | Its single sign-on URL |
| `SAML2_OKTA_IDP_SSO_BINDING` | `redirect` | How login requests reach it: `redirect` or `post` |
| `SAML2_OKTA_IDP_SL_URL` | *none* | Its single logout URL. Without it, logging out only logs out of the application |
| `SAML2_OKTA_IDP_SL_RESPONSE_URL` | `SAML2_OKTA_IDP_SL_URL` | Where logout responses go, when the identity provider wants them elsewhere |
| `SAML2_OKTA_IDP_SL_BINDING` | `redirect` | How logout messages reach it: `redirect` or `post` |
| `SAML2_OKTA_IDP_X509` | *from the metadata file* | The certificate its signatures are checked with. Several PEM blocks are all trusted, for a rollover |
| `SAML2_OKTA_IDP_X509_ENCRYPTION` | `SAML2_OKTA_IDP_X509` | The certificate to encrypt NameIDs for it with |
| `SAML2_OKTA_IDP_CERT_FINGERPRINT` | *none* | Instead of the certificate, the fingerprint of the certificate its signatures carry. Prefer the certificate |
| `SAML2_OKTA_IDP_CERT_FINGERPRINT_ALGORITHM` | *by the fingerprint's length* | `sha256`, `sha384`, `sha512`, or `sha1` with `ALLOW_SHA1` |
| `SAML2_OKTA_IDP_METADATA` | *none* | The identity provider's [metadata file](#reading-the-identity-providers-metadata) |
| `SAML2_OKTA_IDP_METADATA_ENTITYID` | *the first* | Which identity provider of the metadata file to read |
| `SAML2_OKTA_SP_ENTITYID` | `{APP_URL}/saml2/okta/metadata` | The application's entity ID |
| `SAML2_OKTA_SP_ACS_URL` | `{APP_URL}/saml2/okta/acs` | Where the identity provider posts its answer |
| `SAML2_OKTA_SP_SLS_URL` | `{APP_URL}/saml2/okta/sls` | Where the identity provider sends logout messages |
| `SAML2_OKTA_SP_SLS_BINDING` | `redirect` | The binding the metadata asks logout messages to use. The route takes both |
| `SAML2_OKTA_SP_NAMEID_FORMAT` | persistent | The NameID format asked for, as a URN |
| `SAML2_OKTA_SP_X509` | *none* | [The application's certificate](#your-certificate-and-private-key) |
| `SAML2_OKTA_SP_X509_NEW` | *none* | The next certificate, published next to the current one |
| `SAML2_OKTA_SP_PRIVATEKEY` | *none* | The application's private key |
| `SAML2_OKTA_AUTHN_REQUESTS_SIGNED` | `false` | Sign login requests |
| `SAML2_OKTA_LOGOUT_REQUEST_SIGNED` | `false` | Sign logout requests |
| `SAML2_OKTA_LOGOUT_RESPONSE_SIGNED` | `false` | Sign logout responses |
| `SAML2_OKTA_SIGN_METADATA` | `false` | Sign the metadata |
| `SAML2_OKTA_NAMEID_ENCRYPTED` | `false` | Encrypt the NameID of logout requests for the identity provider |
| `SAML2_OKTA_WANT_MESSAGES_SIGNED` | `false` | Require responses and logout responses to be signed as a whole |
| `SAML2_OKTA_WANT_LOGOUT_REQUESTS_SIGNED` | `true` | Require the identity provider's logout requests to be signed. With only a fingerprint, ones sent with HTTP-Redirect can't be checked: give the certificate |
| `SAML2_OKTA_WANT_ASSERTIONS_SIGNED` | `false` | Require assertions to be signed themselves |
| `SAML2_OKTA_WANT_ASSERTIONS_ENCRYPTED` | `false` | Require assertions to be encrypted |
| `SAML2_OKTA_WANT_NAMEID` | `true` | Require a NameID |
| `SAML2_OKTA_WANT_NAMEID_ENCRYPTED` | `false` | Require the NameID to be encrypted |
| `SAML2_OKTA_REQUESTED_AUTHN_CONTEXT` | `true` | The authentication context asked for: `true` for `PasswordProtectedTransport`, `false` for none, or class URNs separated by commas |
| `SAML2_OKTA_REQUESTED_AUTHN_CONTEXT_COMPARISON` | `exact` | `exact`, `minimum`, `maximum` or `better` |
| `SAML2_OKTA_SIGNATURE_ALGORITHM` | `rsa-sha256` | `rsa-sha256`, `rsa-sha384`, `rsa-sha512`, or `rsa-sha1` with `ALLOW_SHA1` |
| `SAML2_OKTA_DIGEST_ALGORITHM` | `sha256` | `sha256`, `sha384`, `sha512`, or `sha1` with `ALLOW_SHA1` |
| `SAML2_OKTA_ENCRYPTION_ALGORITHM` | `aes128-gcm` | How NameIDs are encrypted for the identity provider: `aes128-gcm`, `aes256-gcm`, `aes128-cbc`, `aes256-cbc` |
| `SAML2_OKTA_REJECT_UNSOLICITED_RESPONSES` | `true` | Refuse answers to no request of the application. Set `false` to [allow logins that start at the identity provider](#logins-that-start-at-the-identity-provider) |
| `SAML2_OKTA_ALLOWED_CLOCK_SKEW` | `180` | How many seconds the identity provider's clock may differ |
| `SAML2_OKTA_ALLOW_SHA1` | `false` | Accept SHA-1 |
| `SAML2_OKTA_ALLOW_CBC_ENCRYPTION` | `false` | Accept assertions and NameIDs encrypted with AES-CBC or Triple DES, from signed responses and logout requests only |
| `SAML2_OKTA_ALLOW_REPEAT_ATTRIBUTE_NAME` | `false` | Accept an attribute that comes twice, merging its values |

### Changing the configuration in code

`SamlConfig` is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so you can set it in `with_config`. Your application's `with_config` runs after the provider, so what you set there wins over the environment. Middleware for the routes, and the attributes the metadata asks for, can only be set here:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::http::MiddlewareGroup;
use laravel::http::middleware::Timeout;
use laravel::time::ToSpan as _;
use laravel_saml::{AttributeConsumingService, Contact, RequestedAttribute, SamlConfig, SamlServiceProvider};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(SamlServiceProvider);
        })
        .with_config(|config, _| {
            let saml = config.section_mut::<SamlConfig>();
            saml.routes.middleware = MiddlewareGroup::new().with(Timeout::after(10.seconds()));

            if let Some(okta) = saml.idps.get_mut("okta") {
                okta.security.want_assertions_signed = true;
                okta.contacts.push(Contact::new("technical", "Operations", "ops@example.com"));
                okta.sp.attribute_consuming_service = Some(AttributeConsumingService::new(
                    "Example",
                    vec![RequestedAttribute::new("mail").required(), RequestedAttribute::new("displayName")],
                ));
            }
        })
}
```

An identity provider added here needs everything the variables would give it. `IdentityProviderConfig::from_metadata(xml, None)` reads its part from a metadata document.

## Usage

### Logging users in

When a user comes back from the identity provider and the answer passes [every check](#how-responses-are-checked), the `acs` route dispatches [`SamlLogin`]. The application then logs in *its own* user: listen to the event, find or create your user from what the identity provider said, and log them in with `event.auth::<User>()`, which is the same [`Auth`](https://laravel.com/rust/docs/authentication) your handlers take.

Your `users` table needs columns for the identity provider and the user's NameID there. Users who log in this way never set a password, and some identity providers send no email address, so both may be missing; a new application's table requires them, so change those two columns:

```rust,ignore
table.string("email").nullable().unique();
table.string("password").nullable();
table.string("saml_idp").nullable();
table.string("saml_id").nullable();
table.unique(["saml_idp", "saml_id"]);
```

With those fields on your `User` model, this listener creates the user on their first login and logs them in. Put it in `src/listeners/`, where Laravel finds it:

```rust,no_run
use laravel::auth::{Authenticatable, RememberToken};
use laravel::event::{Event, listener};
use laravel::hash::PasswordHash;
use laravel::model::{create, model};
use laravel::time::Timestamp;
use laravel_saml::{SamlLogin, SamlLogout};

#[model]
#[derive(Authenticatable)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub email: Option<String>,
    pub saml_idp: Option<String>,
    pub saml_id: Option<String>,
    #[serde(skip)]
    pub password: Option<PasswordHash>,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[listener]
pub async fn log_in_saml_user(event: Event<SamlLogin>) -> laravel::Result<()> {
    let saml = &event.user;
    // Without a NameID (`WANT_NAMEID=false`) there is no one to find: refuse.
    if saml.name_id.is_empty() {
        return Err(laravel::abort(403));
    }
    let existing = User::first_where(User::saml_idp.eq(&event.idp) & User::saml_id.eq(&saml.name_id)).await?;

    let user = match existing {
        Some(user) => user,
        None => {
            let email = saml.first("mail");
            // Another account has this address: link them only as said below.
            if let Some(email) = email
                && User::first_where(User::email.eq(email)).await?.is_some()
            {
                return Err(laravel::abort(409));
            }
            create!(User {
                name: saml.first("displayName").unwrap_or(&saml.name_id),
                email: email,
                saml_idp: &event.idp,
                saml_id: &saml.name_id,
            })
            .await?
        }
    };

    event.auth::<User>().await?.login(&user).await?;

    Ok(())
}

#[listener]
pub async fn log_out_saml_user(event: Event<SamlLogout>) -> laravel::Result<()> {
    event.auth::<User>().await?.logout().await
}
```

Find users by the identity provider's name and the NameID, which stays the same when their email address changes. When another account already has the address, such as one that logs in with a password or the same person through another identity provider, the listener refuses the login with `409 Conflict` rather than make a second account the unique address would refuse. Linking the SAML login to that account instead lets whoever administers the identity provider log in as anyone whose address they can give their users, so do it only for identity providers you trust that much. The NameID's format isn't compared with `SP_NAMEID_FORMAT`, since identity providers often answer with another one; if yours can send several formats for the same people, keep `saml.name_id_format` with the NameID and find users by both.

The answer says how the user authenticated, but nothing makes the identity provider honor what the login request asked for (`REQUESTED_AUTHN_CONTEXT`, `.force_authn(true)`): login requests aren't signed by default, and a user can change them on the way. When a page needs a second factor, check `saml.authn_context` in the listener, with the class your identity provider sends for it:

```rust,ignore
if saml.authn_context.as_deref() != Some("http://schemas.microsoft.com/claims/multipleauthn") {
    return Err(laravel::abort(403));
}
```

To refuse a login, return an error from the listener; it becomes the response. `laravel::abort(403)` refuses with `403 Forbidden`. A listener that returns without logging anyone in leaves the user a guest, and they are still redirected.

After the event, the user goes to the page they asked for (`returnTo`, see below), or the page a guest asked for before [`Authenticate`](https://laravel.com/rust/docs/authentication#redirecting-guests) sent them to log in, or `SAML2_LOGIN_ROUTE`.

The events are dispatched inside the request, so listen to them directly, as above, and not with `#[listener(queued)]`.

### Sending users to the identity provider

Link to the `login` route. `returnTo` is where the user goes once logged in; it must be a path, or a URL on your application's host, and anything else is dropped so the route can't send users to another site:

```html
<a href="/saml2/okta/login?returnTo=/dashboard">Log in with Okta</a>
```

From a handler, start the login yourself. This makes it the page [`Authenticate`](https://laravel.com/rust/docs/authentication#marking-pages) sends guests to:

```rust,no_run
use laravel::prelude::*;

#[laravel::auth::page(login)]
pub async fn login(session: Session) -> laravel::Result<Response> {
    Ok(laravel_saml::idp("okta")?.login().send(&session)?)
}
```

`login()` also takes `.return_to(url)`, `.force_authn(true)` to make the user authenticate again, `.is_passive(true)` to ask the identity provider not to show anything, `.subject(name_id)` to ask for a given user, `.without_name_id_policy()`, and `.with([("key", "value")])` for more query parameters. `.url(&session)` returns the identity provider's URL instead of a response, for the HTTP-Redirect binding. Each login request is remembered in the session until it is answered or `SAML2_REQUEST_LIFETIME` passes, and an answer to any other request is refused.

### What the identity provider tells you

[`SamlUser`], in `event.user`, is what the identity provider said about the user, all of it from a signed assertion, except as the table says:

| Field or method | What it holds |
| --- | --- |
| `name_id`, or `id()` | The user's NameID: opaque with the persistent and transient formats, an email address with the email format |
| `name_id_format`, `name_qualifier`, `sp_name_qualifier` | The NameID's format and qualifiers |
| `attributes` | Every attribute by name, each with all its values, in order |
| `attribute("groups")` | Every value of one attribute |
| `first("mail")` | The first value of one attribute |
| `friendly_attributes`, `attribute_with_friendly_name("mail")` | The same, by the attributes' friendly names, for identity providers that name attributes by URN |
| `session_index` | The identity provider's session, which single logout uses |
| `session_not_on_or_after` | When the identity provider wants the application's session to end, if it says |
| `authn_instant`, `authn_context` | When and how the user authenticated |
| `issuer`, `assertion_id` | The identity provider's entity ID, and the assertion's ID |
| `response_id` | The response's ID, when the identity provider signed the response itself, `None` otherwise |
| `raw_response`, `raw_assertion` | The response's XML and the assertion's (decrypted), with `SAML2_RAW_ASSERTION=true`, as they came. When only the assertion is signed, nothing vouches for the rest of the response, and signatures never cover comments: keep them for logs and audits, and read values from the fields above |

Attribute names depend on the identity provider: Okta and Keycloak use the names you map, Entra ID uses claim URIs such as `http://schemas.xmlsoap.org/ws/2005/05/identity/claims/emailaddress`, and many universities use `urn:oid:` names with friendly names.

### Logging out

There are two ways a user logs out, as in the PHP package.

**From the application.** Send the user to the `logout` route:

```html
<a href="/saml2/okta/logout?returnTo=/">Log out</a>
```

The route dispatches [`SamlLogout`] at once, so your listener logs the user out of the application even if the identity provider never answers. Then it sends a logout request for the user's NameID and session to the identity provider, which logs them out there (and of the other applications of the same single sign-on), and sends them back to the `sls` route, which sends them on to `returnTo` or `SAML2_LOGOUT_ROUTE`. When the identity provider has no single logout URL, or the user didn't log in through it in this session, the route redirects there at once.

**From the identity provider.** When the user logs out elsewhere, the identity provider sends a logout request to the `sls` route. It must be signed (unless `WANT_LOGOUT_REQUESTS_SIGNED=false`), issued in the last five minutes give or take the clock skew, and used once. If it names the user that logged in through it in this browser, [`SamlLogout`] is dispatched and your listener logs them out; then the route answers the identity provider, which carries on. A request for another user, or for a browser without a SAML login, is answered without logging anyone out. The answer is signed with `LOGOUT_RESPONSE_SIGNED`, but never the answer to an unsigned request.

The `log_out_saml_user` listener [above](#logging-users-in) handles both. `event.origin` says which it was.

### When a login fails

When an answer from the identity provider fails a check, the route flashes why into the session and redirects to `SAML2_ERROR_ROUTE`. Read it with `laravel_saml::failure`:

```rust,no_run
use laravel::prelude::*;

pub async fn login_failed(session: Session) -> String {
    match laravel_saml::failure(&session) {
        Some(failure) => format!("We couldn't log you in through {} ({}).", failure.idp, failure.error),
        None => "We couldn't log you in.".to_owned(),
    }
}
```

`failure.error` is a short name for the reason, such as `invalid_signature`, `expired`, `not_yet_valid`, `wrong_audience`, `wrong_destination`, `wrong_issuer`, `wrong_in_response_to`, `unsolicited`, `replayed`, `status`, `decryption_failed`, `encryption_algorithm_not_allowed` or `sha1_refused`. `failure.reason` says what was wrong in a sentence, sometimes quoting values from the message, shortened and with control characters escaped; show it to your developers rather than to everyone. Every failure is also written to the log as a warning.

### Logins that start at the identity provider

When users start from the identity provider's portal, there is no request of the application to answer, and such answers are refused by default. To accept them from an identity provider:

```ini
SAML2_OKTA_REJECT_UNSOLICITED_RESPONSES=false
```

Allow it only for identity providers whose users need to start there. An answer that names no request can come from any website, so a page on another site can sign a visitor in to your application as the account of whoever made that page, as with any service provider that accepts logins started at the identity provider.

Answers that name a request still have to name one this browser sent. Every other check stays: the signature, the audience, the times, and that each assertion is used once. The identity provider may send a `RelayState` with a page to go to; like `returnTo`, it is used only when it is on your application's host.

### The routes

For each identity provider, with the default prefix:

| Method | Path | What it does |
| --- | --- | --- |
| `GET` | `/saml2/{idp}/metadata` | The application's metadata for the identity provider (`text/xml`). Signed with `SIGN_METADATA` |
| `GET` | `/saml2/{idp}/login` | Sends the user to log in, with `?returnTo=` |
| `GET` | `/saml2/{idp}/logout` | Logs the user out, with `?returnTo=` |
| `POST` | `/saml2/{idp}/acs` | Where the identity provider posts its answer. Answers with a page that posts it again |
| `PUT` | `/saml2/{idp}/acs` | The answer posted again by that page: checks it, dispatches `SamlLogin`, redirects |
| `GET` | `/saml2/{idp}/acs` | With [the fake](#testing-your-application), logs its user in; otherwise refused, as answers must be posted |
| `GET` | `/saml2/{idp}/sls` | Logout requests and responses with HTTP-Redirect; dispatches `SamlLogout` |
| `POST` | `/saml2/{idp}/sls` | Logout requests and responses with HTTP-POST. Answers with a page that posts them again |
| `PUT` | `/saml2/{idp}/sls` | Those posted again by that page |

The identity provider's page posts its answer to the application from another site, and browsers send no `SameSite=Lax` session cookie with such a post. So the `POST` routes run outside the `web` group, without a session (starting one there would replace the user's) and without CSRF protection. They answer `400` unless the form holds exactly one `SAMLResponse` or `SAMLRequest` that decodes to a message no larger than `SAML2_MAX_MESSAGE_SIZE` (and a `RelayState` of at most 8 KiB). Otherwise they answer with a page that posts the same form again, to the same address with `?_method=PUT`, from the application's own site, so the browser sends the session cookie this time. Its script does that at once; without JavaScript, the user clicks *Continue*. The framework's method spoofing routes that second post as a `PUT`, in the `web` group, without CSRF protection, like the `GET` that a redirect would make, and that route does the work. Nothing is kept between the two posts: the message goes back only to the browser that posted it. (A redirect would turn the post into a `GET`, whose URL can't hold the message, and keeping it on the server for the `GET` would let anyone store messages there.)

Each kind of route counts each client's requests apart: the `metadata`; `login` and `logout`; the two `acs` routes; and the two `sls` routes. Each client may make 600 requests a minute to each (`SAML2_ROUTES_THROTTLE`), counted by IP address for guests and by user for logged-in users; the limit is a rate, so the requests used come back at 10 a second. IPv6 guests on one `/64` network share a count, as Laravel Rust counts guests since 0.5, so changing addresses within a network doesn't start a new count. A login counts once against `login` and twice against `acs`. Everyone behind one IP address shares its counts: an office behind one NAT gets 300 logins a minute. Behind a load balancer or reverse proxy, [trust it](https://laravel.com/rust/docs/middleware#trusting-proxies), or every client has the proxy's address and shares one count; `X-Forwarded-For` from anywhere else is ignored. Messages are parsed and checked off the async workers, `SAML2_MAX_CONCURRENT_CHECKS` at a time, so slow ones don't hold up other requests.

To register the routes yourself, set `SAML2_USE_ROUTES=false` and route [`laravel_saml::handlers`](https://docs.rs/laravel-saml/latest/laravel_saml/handlers/index.html) as the provider does, adding the throttles you want:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::http::middleware::PreventRequestForgery;
use laravel_saml::{SamlServiceProvider, handlers};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(SamlServiceProvider);
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/sso/{idp}/login", handlers::login);
                route.get("/sso/{idp}/logout", handlers::logout);
                route.get("/sso/{idp}/acs", handlers::acs);
                route.put("/sso/{idp}/acs", handlers::acs).without_middleware::<PreventRequestForgery>();
                route.get("/sso/{idp}/sls", handlers::sls);
                route.put("/sso/{idp}/sls", handlers::sls).without_middleware::<PreventRequestForgery>();
            });
            // Outside the `web` group: no session, and no CSRF protection.
            routing.routes(|route| {
                route.get("/sso/{idp}/metadata", handlers::metadata);
                route.post("/sso/{idp}/acs", handlers::acs_post);
                route.post("/sso/{idp}/sls", handlers::sls_post);
            });
        })
}
```

With other paths than the provider's, set `SAML2_ROUTES_PREFIX` to match (here `/sso`), or the URLs of each identity provider (`SAML2_<IDP>_SP_ACS_URL`, `SAML2_<IDP>_SP_SLS_URL` and `SAML2_<IDP>_SP_ENTITYID`).

### How responses are checked

This is the part of SAML where mistakes let people log in as someone else, so here is everything the `acs` route checks before it dispatches [`SamlLogin`]:

- The XML is parsed without DTDs: a document with a `DOCTYPE` or an entity declaration is refused, so external entities and entity expansion can't happen. Before it is parsed, one pass over its bytes refuses messages larger than `SAML2_MAX_MESSAGE_SIZE` (512 KiB), with more than 64 attributes on an element, a namespace URI longer than 1 KiB, more than 64 namespace declarations in scope at an element, more than one declaration for each 64 bytes of `SAML2_MAX_MESSAGE_SIZE` in the whole message (8,192 at 512 KiB; Okta and Shibboleth declare two on every attribute value), or elements nested deeper than 64; the parser then refuses more than `SAML2_MAX_MESSAGE_NODES` (20,000) nodes.
- What a message costs to check is bounded by its size. Parsing is one pass over it. Exclusive canonicalization, which signatures are checked with, writes a namespace declaration again on every element that uses it when no element above it in the output did, so a small message can have a canonical form thousands of times its size. The canonical form goes into the digest as it is written, never held whole, and the check stops when it passes four times the message's size and 64 KiB. Signed SAML messages stay under that: the most a real one grows is under three times, when an identity provider declares `xsi` once and writes `xsi:type` on every empty value, as SimpleSAMLphp does. The largest messages that pass take milliseconds. Messages are checked `SAML2_MAX_CONCURRENT_CHECKS` at a time.
- A message posted with HTTP-POST is base64 in a form, a third larger than the XML, and the framework refuses request bodies over 2 MB. To accept messages over about 1.4 MiB, raise `SAML2_MAX_MESSAGE_SIZE` and add `LimitBody::megabytes(n)` to `SamlConfig::routes.middleware` (see [Changing the configuration in code](#changing-the-configuration-in-code)).
- The response holds exactly one assertion, encrypted or not, in the whole document, directly under the response. A second assertion anywhere, such as hidden in `Extensions` or in a signature, is refused, as are two elements with the same `ID`. These are the signature wrapping attacks.
- A signature is only accepted on the response or on its assertion, as their own child. It must reference its parent element by its `ID`, use one `Reference` with the enveloped-signature transform and exclusive or inclusive canonicalization and nothing else, and no `Object`. Its `KeyInfo` is never trusted: the key is the identity provider's certificate from the configuration. The signature over `SignedInfo` is checked first, so a message nobody signed is refused before its signed element is canonicalized. A genuine signature copied from another message, such as the attacker's own login, passes that check whatever element now has its ID, which is why canonicalization has its own limit (above). Every signature present must verify, at least one of the response and the assertion must be signed, and `WANT_MESSAGES_SIGNED` and `WANT_ASSERTIONS_SIGNED` require each.
- What the application reads comes only from the assertion whose signature was verified, or from the response the verified signature covers. The response's own `InResponseTo` and `ID` count only when its signature was verified.
- A NameID or attribute value is all of its text: a comment inside it, which signatures don't cover, can't cut `admin@example.com<!---->.evil.example` short.
- An encrypted assertion is decrypted with the application's key after the response's signature, if any, was checked. AES-GCM is accepted; AES-CBC and Triple DES only when allowed and inside a signed response. Every decryption failure gives the same answer, and when the response isn't signed, so does every other failure until the decrypted assertion's own signature has been checked. The decrypted assertion is read with only the namespace prefixes it uses declared around it.
- The issuer of the assertion and of the response is the identity provider's entity ID. The `Destination` is the `acs` URL (and present when the response is signed). The audience is the application's entity ID.
- A bearer `SubjectConfirmation` names the `acs` URL as its `Recipient` and hasn't expired. The assertion's `NotBefore` and `NotOnOrAfter` hold now, give or take `ALLOWED_CLOCK_SKEW`.
- The response answers a login request this browser sent and is still waiting for, and each request is answered once, unless the response answers none and [unsolicited responses are allowed](#logins-that-start-at-the-identity-provider). The assertion's `InResponseTo` is what counts; the response's counts too only when the response is signed, so adding one to an unsigned response can't turn a login started at the identity provider into an answer to your request.
- Each assertion is used once: the identity provider's entity ID and the assertion's ID are kept in the cache until the assertion's last `NotOnOrAfter`, and a second use is refused.
- SHA-1 is refused unless allowed, and so are RSA keys under 2048 bits.

Logout requests and responses are checked for their signature (in the query string with HTTP-Redirect, in the XML with HTTP-POST; required for logout requests by default), issuer, destination, and that a logout response answers this browser's logout request. Logout requests must also be fresh (issued in the last five minutes, and not past their `NotOnOrAfter`, give or take the skew) and are used once. A logout request's NameID encrypted with CBC is only read when CBC is allowed and the request is signed.

## Testing your application

Your tests shouldn't need an identity provider. `laravel_saml::fake()` stands in for every identity provider until it is dropped: the `acs` route logs in the user you give it, without an answer to check, and dispatches `SamlLogin` as a real login does, so your listener runs. The `login` route still redirects to the identity provider, and the `logout` and `sls` routes log out without asking it.

This test uses the listener from [Logging users in](#logging-users-in), a `/dashboard` route that needs a logged-in user, and the `okta` identity provider of [One identity provider](#one-identity-provider) in the environment your tests read (`.env.testing`, or `.env` when there is none). `#[laravel::test]` builds the application with your `src/testing.rs`, and its `refresh_database()` gives each test an empty database:

```rust,ignore
use laravel::testing::prelude::*;
use laravel_saml::SamlUser;

#[laravel::test]
async fn users_log_in_with_okta(app: Application) -> laravel::Result<()> {
    let saml = laravel_saml::fake().login_as(
        "okta",
        SamlUser::fake("00u1a2b3c4").attribute("mail", ["jane@example.com"]).attribute("displayName", ["Jane Doe"]),
    );

    app.get("/saml2/okta/login").await.assert_redirect();
    saml.assert_redirected("okta");

    let response = app.get("/saml2/okta/acs").await;
    response.assert_redirect();

    app.get("/dashboard").with_cookies_from(&response).await.assert_ok();
    app.assert_database_has("users", json!({ "email": "jane@example.com", "saml_id": "00u1a2b3c4" })).await;

    Ok(())
}
```

`SamlUser::fake(name_id)` takes `.attribute(name, values)`, `.friendly_attribute(name, friendly_name, values)`, `.name_id_format(..)` and `.session_index(..)`. The fake has `assert_redirected(idp)` and `assert_logged_out(idp)`. Without a user for an identity provider, its `acs` route fails as a refused login does.

## Coming from the PHP package

| aacotroneo/laravel-saml2 | laravel-saml |
| --- | --- |
| `Aacotroneo\Saml2\Saml2ServiceProvider` | `SamlServiceProvider` |
| `config/saml2_settings.php`, `idpNames` | `SamlConfig`, `SAML2_IDPS` |
| `config/saml2/{idp}_idp_settings.php` | `IdpConfig`, read from `SAML2_<IDP>_*` |
| `$this_idp_env_id` | The name in capitals: `SAML2_OKTA_*` for `okta` |
| `SAML2_<ID>_SP_x509`, `SAML2_<ID>_SP_PRIVATEKEY`, `SAML2_<ID>_SP_ENTITYID` | `SAML2_<IDP>_SP_X509`, `SAML2_<IDP>_SP_PRIVATEKEY`, `SAML2_<IDP>_SP_ENTITYID` |
| `SAML2_<ID>_IDP_ENTITYID`, `_IDP_SSO_URL`, `_IDP_SL_URL`, `_IDP_x509` | The same, with `_IDP_X509` in capitals |
| `SAML2_<ID>_IDP_x509_SIGNING_0` (`x509certMulti`) | Several PEM blocks in `SAML2_<IDP>_IDP_X509`, and `SAML2_<IDP>_IDP_X509_ENCRYPTION` |
| `certFingerprint`, `certFingerprintAlgorithm` | `SAML2_<IDP>_IDP_CERT_FINGERPRINT`, `..._ALGORITHM` (SHA-1 only with `ALLOW_SHA1`) |
| `x509certNew` | `SAML2_<IDP>_SP_X509_NEW` |
| The `security` block | `SecurityConfig`, the `SAML2_<IDP>_*` variables of the same names |
| `contactPerson`, `organization` | `SAML2_CONTACT_*`, `SAML2_ORGANIZATION_*`, or `IdpConfig::contacts` and `organization` |
| `IdPMetadataParser::parseXML` | `SAML2_<IDP>_IDP_METADATA`, `IdentityProviderConfig::from_metadata` |
| `useRoutes`, `routesPrefix`, `routesMiddleware` | `SAML2_USE_ROUTES`, `SAML2_ROUTES_PREFIX`, `SamlConfig::routes.middleware` |
| `loginRoute`, `logoutRoute`, `errorRoute` | `SAML2_LOGIN_ROUTE`, `SAML2_LOGOUT_ROUTE`, `SAML2_ERROR_ROUTE` |
| `route('saml2_login', 'okta')` | `/saml2/okta/login` |
| `Saml2LoginEvent`, `$event->getSaml2User()` | `SamlLogin`, `event.user` |
| `Saml2LogoutEvent` | `SamlLogout` |
| `Auth::login($user)` in the listener | `event.auth::<User>().await?.login(&user).await?` |
| `$user->getUserId()`, `getNameId()` | `user.id()`, `user.name_id` |
| `getAttributes()`, `getAttribute($name)` | `user.attributes`, `user.attribute(name)`, `user.first(name)` |
| `getAttributesWithFriendlyName()` | `user.friendly_attributes` |
| `getSessionIndex()` | `user.session_index` |
| `getRawSamlAssertion()` | `user.raw_response`, with `SAML2_RAW_ASSERTION=true` |
| `getIntendedUrl()` | `event.redirect_to` |
| `$event->getSaml2Auth()->getLastMessageId()` | `user.response_id` (when the response is signed); replays are refused for you |
| `Saml2Auth::loadOneLoginAuthFromIpdConfig('okta')` | `laravel_saml::idp("okta")?` |
| `$saml2Auth->login($returnTo, ...)` | `idp.login().return_to(..).send(&session)?` |
| `$saml2Auth->logout(...)` | The `logout` route |
| `$saml2Auth->getMetadata()` | `idp.metadata()?` |
| `session('saml2_error')`, `saml2_error_detail` | `laravel_saml::failure(&session)` |
| A controller of your own (`saml2_controller`) | `SAML2_USE_ROUTES=false` and [`laravel_saml::handlers`](#the-routes) |

Some things work differently:

- The response must answer a login request that this browser sent and is still waiting for. The PHP package passes no request ID to php-saml, so it accepts any signed response, including one meant for someone else's browser.
- The identity provider's post is answered with a page that posts the same form again from the application's own site, so that the session cookie (`SameSite=Lax`) comes with it and the answer can be matched with this browser's request. Browsers do that at once with JavaScript; without it, the user clicks *Continue*.
- Each assertion is used once. The PHP package leaves replay protection to your listener.
- `returnTo` and `RelayState` are only followed to your own host. The PHP package redirects to any `RelayState`.
- The checks of php-saml's `strict` mode are always on, and some are stricter: a bearer `SubjectConfirmation` needs a `Recipient` and a `NotOnOrAfter`, every `AudienceRestriction` must name the application, a signed response needs a `Destination`, and the `Destination` must be the `acs` URL itself rather than start with it.
- The `logout` route uses the NameID and session of the user's SAML login, kept in the session, instead of `nameId` and `sessionIndex` in the query string, and dispatches `SamlLogout` before it sends the user to the identity provider, rather than when the identity provider answers. An identity provider's logout request only logs out the user it names.
- The identity provider's logout requests must be signed, as SAML's profiles say; php-saml requires that only with `wantMessagesSigned`. Set `WANT_LOGOUT_REQUESTS_SIGNED=false` for one that doesn't sign them.
- Logout messages may come with HTTP-POST too, signed in the XML. Login and logout requests can be sent with HTTP-POST.
- HTTP-Redirect signatures are always checked over the query string as it came, so `retrieveParametersFromServer` and `lowercaseUrlencoding` (for AD FS) aren't needed. A query string with `Signature` but no `SigAlg` is refused; php-saml assumes RSA-SHA1.
- SHA-1 is refused unless you allow it, and `rsa-1_5` key transport is always refused. php-saml 4 refuses `rsa-1_5` by default and has a setting to allow it; this crate has none.
- AES-CBC and Triple DES are refused unless you allow them, and then only inside a signed response; php-saml accepts them by default (`allowCBCEncryption`).
- The fingerprint's algorithm defaults to the one its length says, rather than SHA-1.
- URLs come from `APP_URL`, so `proxyVars` and `baseurl` aren't needed.
- A failed logout redirects to `SAML2_ERROR_ROUTE` with the reason, instead of throwing.

Not carried over: XML schema validation (`wantXMLValidation`; the elements the checks read are checked instead), the `debug` setting (failures are logged), the `compress` settings (HTTP-Redirect messages are always deflated, HTTP-POST ones never), `relaxDestinationValidation`, `destinationStrictlyMatches` and `requireDestination`, `rejectUnsolicitedResponsesWithInResponseTo` (replaced by `REJECT_UNSOLICITED_RESPONSES`), metadata signed with another key than the application's (`signMetadata` with key files), encrypted attributes (refused, as in php-saml), the HTTP-Artifact and SOAP bindings, and `x509certMulti` lists by index.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace:

```shell
cargo test -p laravel-saml
cargo clippy -p laravel-saml --all-targets -- -D warnings
```

### The XML security code

XML signatures and encryption are where SAML implementations break, so the choice was made with care. The options compared, in December 2026:

| Option | System libraries | Licence | Notes |
| --- | --- | --- | --- |
| [samael](https://crates.io/crates/samael) 0.0.22 with its `xmlsec` feature | libxml2, libxmlsec1, OpenSSL, and libclang to build | MIT | The oldest SAML crate (2020). Its signature checks come from xmlsec1, a mature C library, but parsing untrusted XML happens in C, and builds depend on the xmlsec1 and libxml2 versions installed |
| [xmlsec](https://crates.io/crates/xmlsec) 0.3 | the same | MIT | Bindings only; every SAML check would still be needed |
| [bergshamra](https://crates.io/crates/bergshamra) 0.12 | none | BSD-2-Clause | A pure-Rust port of xmlsec1 from 2026, with its own XML parser and crypto layer. General-purpose: XPath transforms, external references, key managers, all of which SAML must turn off |
| [xml-sec](https://crates.io/crates/xml-sec) 0.7 | none | Apache-2.0 AND MIT | Pure Rust, from 2026, over 250,000 lines with post-quantum algorithms and an XSLT engine: a large surface to review for what SAML needs |
| A narrow implementation on reviewed primitives | none | MIT | Only what SAML needs, with the checks tied to the parse |

This crate takes the last option. XML is parsed by [roxmltree](https://crates.io/crates/roxmltree), which refuses DTDs and checks well-formedness strictly. A first pass over the bytes refuses the shapes that make parsing slow before roxmltree reads them. Exclusive and inclusive canonicalization (with `InclusiveNamespaces`) are about 400 lines in `src/xml/c14n.rs`, walking the parsed tree without recursion and keeping a stack of each element's own namespace declarations, so an element that declares nothing costs nothing; the output goes into the digest a chunk at a time, up to its limit. Signatures are verified with [ring](https://crates.io/crates/ring), which Laravel Rust already uses through rustls, and made with the [rsa](https://crates.io/crates/rsa) crate, whose 0.10 release is the one with the constant-time fixes for the Marvin attack (RUSTSEC-2023-0071); it also does RSA-OAEP. AES-CBC, AES-GCM and Triple DES (decryption only) come from RustCrypto's [aes](https://crates.io/crates/aes), [cbc](https://crates.io/crates/cbc), [aes-gcm](https://crates.io/crates/aes-gcm) and [des](https://crates.io/crates/des). The SAML layer reads the user only from the element a verified signature covers, which is what keeps signature wrapping out; a general XML security library would leave that to this crate anyway.

An independent review of the first version found no way to log in as someone else, and confirmed the signature, wrapping, canonicalization and encryption checks. It found ways to spend seconds to minutes of CPU with one unauthenticated message (attributes and namespace declarations that roxmltree and the canonicalization handled in quadratic time), an unsigned `InResponseTo` that could turn a captured login started at the identity provider into an answer to the attacker's own request, CBC accepted by default with a timing difference, posted forms kept in the cache without a SAML message, unsigned logout requests accepted by default, and unbounded text in failure reasons. With the same canonicalization as before, a message with 10,000 namespace declarations and 40,000 elements took 43 s (exclusive) in a release build; after the fixes it takes 9 ms, and the parser's first pass refuses it before that.

A second round confirmed those fixes and found more. Anyone who can log in at the identity provider could copy the signature of their own login (or of the identity provider's signed metadata) onto a message whose canonical form was thousands of times its size, because the signature over `SignedInfo` verifies and the first pass limited how many namespaces a message declares, not how long they are: 80 KB made the server canonicalize 131 MB, and 512 KiB could have asked for about 7.8 GB. Now namespace URIs are at most 1 KiB, the canonical form is fed to the digest as it is written and stops at a limit, and checks run a few at a time. It also found that the routes the identity provider posts to still kept any posted base64 in the cache for a minute (they now keep nothing: the browser posts the form again from the application's page), that the fixed limit of 4,096 namespace declarations refused Okta-style responses with 2,100 group values (it now follows the message size), and that one throttle for every route let anyone behind the same address lock the others' logins out by fetching the metadata (each kind of route now counts apart, at 600 a minute). A third round found the fixes sound and fit to publish, and that a limit of twice the message refused SimpleSAMLphp-style responses with thousands of empty values, which grow almost three times when canonicalized; the limit is now four times the message and 64 KiB. The reproductions of all three rounds are in the test suites, as the `finding_*` and `compat_*` tests.

### The tests

- Unit tests for parsing limits, canonicalization, signatures, encryption, metadata, the bindings, times and settings. Canonicalization is compared byte for byte with libxml2's (`xmllint --exc-c14n` and `--c14n`, kept in `tests/fixtures/c14n`) for a document of edge cases and for messages of both identity providers. The rewritten canonicalization gave the same bytes as the first one for the review's 2,000 random cases, whose exclusive outputs all equal libxml2's.
- Tests inside a booted application (`tests/package.rs`): logins with signed, encrypted and unsigned answers, the page that posts the identity provider's form again and what the `POST` routes refuse, answers to other requests, replays (also of a real SimpleSAMLphp response, at the time it was made), `returnTo` and `RelayState` to other sites and outside ASCII, logout both ways with signatures and replays, metadata, settings errors, configuration in code, large messages and the body limit, throttling per kind of route and behind one address, the time hostile messages take (also under a genuine signature copied from another message), and the fake, with the README's test.
- A hostile suite (`tests/hostile.rs`) built from real responses of SimpleSAMLphp 2.5 (xmlseclibs) and pysaml2 7.5 (xmlsec1), kept in `tests/fixtures/`: changed values, removed and moved signatures, the eight signature wrapping attacks of SAML Raider (XSW1 to XSW8) and six variants, against three responses, wrong audience, destination, recipient, issuer and subject confirmation signed by the identity provider's key, expired and early assertions with the clock skew, unknown `InResponseTo`, comments, CDATA and character references inside the NameID, DTDs and entities, other certificates and keys, fingerprints, SHA-1, CBC refused without a signed response, changed ciphertexts (which must all get the same answer, in the same time), logout messages with bad signatures, messages shaped to be slow, which must be refused in milliseconds, also when they carry a genuine signature copied from another message, and Okta-style responses with thousands of group values, which must pass.
- While the crate was written, `xmlsec1` verified the signatures it makes (RSA-SHA256, 384 and 512, on responses, assertions and metadata) and decrypted what it encrypts (AES-CBC and AES-GCM).

The crate was also run for real: a scratch application set up only from this README, served with `serve`, logged in and out over HTTP against SimpleSAMLphp and pysaml2 identity providers running locally, with a script that follows redirects and submits the identity providers' forms as a browser does, including dropping `SameSite=Lax` cookies on cross-site posts, and with Google Chrome, headless, through the same logins and logouts, with JavaScript and without. Two processes of the application sharing a database cache and sessions were tested too: an answer posted to one was posted again to the other, which logged the user in, and the same answer sent again was refused as a replay by the first. It has not been run against commercial identity providers (Okta, Entra ID, AD FS, Google); their documented settings are the ones above. If one of them behaves differently, please open an issue with the failure's `error` and `reason`.

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).

[`SamlLogin`]: https://docs.rs/laravel-saml/latest/laravel_saml/struct.SamlLogin.html
[`SamlLogout`]: https://docs.rs/laravel-saml/latest/laravel_saml/struct.SamlLogout.html
[`SamlUser`]: https://docs.rs/laravel-saml/latest/laravel_saml/struct.SamlUser.html
