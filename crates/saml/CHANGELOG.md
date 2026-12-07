# Changelog

All notable changes to `laravel-saml` are documented here.

## 0.1.0

- `SamlServiceProvider`, which reads the `SAML2_*` variables of aacotroneo/laravel-saml2: several identity providers named in `SAML2_IDPS`, each with its entity ID, single sign-on and logout URLs and bindings, certificates (several for a rollover) or a fingerprint, and the application's own key pair with a next certificate. Settings that can't work stop the application from starting.
- Identity provider settings read from its metadata file, with `SAML2_<IDP>_IDP_METADATA` or `IdentityProviderConfig::from_metadata`.
- The routes `metadata`, `login`, `logout`, `acs` and `sls` for each identity provider, under a prefix and with middleware you choose, or none so you can route the `handlers` yourself. Posted answers are handed to a `GET` of the same route, so the session cookie (`SameSite=Lax`) comes along.
- Login and logout requests with the HTTP-Redirect or HTTP-POST binding, signed in the query string or in the XML, with `ForceAuthn`, `IsPassive`, a requested authentication context, and `returnTo` kept to the application's own host.
- Responses checked as described in the README: one assertion, signatures only on the response or the assertion and bound to them (no signature wrapping), issuer, audience, destination, recipient, bearer subject confirmation, times with clock skew, the request this browser sent, each assertion used once, no DTDs, comments that can't cut values short, and SHA-1 only when allowed.
- Encrypted assertions and NameIDs: RSA-OAEP key transport, AES-GCM, and AES-CBC and Triple DES unless turned off. NameIDs of logout requests encrypted for the identity provider.
- Single logout started by the application or by the identity provider, which only logs out the user it names.
- The application's metadata, signed when asked.
- `SamlLogin` and `SamlLogout` events, with `event.auth::<User>()` to log your own user in and out, and `SamlUser` with the NameID, multi-valued attributes by name and friendly name, the session index and, when asked, the raw XML.
- `laravel_saml::failure`, with the reason a login or logout failed.
- `laravel_saml::fake()` for your tests.
