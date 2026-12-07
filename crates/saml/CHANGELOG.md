# Changelog

All notable changes to `laravel-saml` are documented here.

## 0.1.0

- `SamlServiceProvider`, which reads the `SAML2_*` variables of aacotroneo/laravel-saml2: several identity providers named in `SAML2_IDPS`, each with its entity ID, single sign-on and logout URLs and bindings, certificates (several for a rollover) or a fingerprint, and the application's own key pair with a next certificate. Settings that can't work stop the application from starting.
- Identity provider settings read from its metadata file, with `SAML2_<IDP>_IDP_METADATA` or `IdentityProviderConfig::from_metadata`.
- The routes `metadata`, `login`, `logout`, `acs` and `sls` for each identity provider, under a prefix and with middleware you choose, or none so you can route the `handlers` yourself. The identity provider's posts are answered with a page that posts the same form again from the application's own site, as a `PUT` of the same route, so the session cookie (`SameSite=Lax`) comes along and nothing is kept between the two.
- Login and logout requests with the HTTP-Redirect or HTTP-POST binding, signed in the query string or in the XML, with `ForceAuthn`, `IsPassive`, a requested authentication context, and `returnTo` kept to the application's own host.
- Responses checked as described in the README: one assertion, signatures only on the response or the assertion and bound to them (no signature wrapping), issuer, audience, destination, recipient, bearer subject confirmation, times with clock skew, the request this browser sent (the response's own `InResponseTo` only when it is signed), each assertion used once, no DTDs, comments that can't cut values short, and SHA-1 only when allowed.
- Messages are bounded before they are parsed: 512 KiB and 20,000 nodes by default (`SAML2_MAX_MESSAGE_SIZE`, `SAML2_MAX_MESSAGE_NODES`), 64 attributes on an element, namespace URIs of at most 1 KiB, 64 namespace declarations in scope, one for each 64 bytes of the size limit in a message (8,192 by default), 64 levels of nesting. The canonical form of a signed element goes into its digest as it is written and stops at twice the message's size and 64 KiB, so a genuine signature copied onto other content costs no more than that. Messages are checked off the async workers, `SAML2_MAX_CONCURRENT_CHECKS` at a time (the number of CPUs by default), and each kind of route is throttled apart, to 600 requests a minute per client (`SAML2_ROUTES_THROTTLE`).
- Encrypted assertions and NameIDs: RSA-OAEP key transport and AES-GCM. AES-CBC and Triple DES only with `ALLOW_CBC_ENCRYPTION`, and only inside a signed response or logout request. NameIDs of logout requests encrypted for the identity provider.
- Single logout started by the application, which logs the user out of the application before asking the identity provider, or by the identity provider, whose logout requests must be signed (`WANT_LOGOUT_REQUESTS_SIGNED`), fresh and used once, and only log out the user they name. An answer to an unsigned logout request is never signed.
- The routes the identity provider posts to answer `400` unless the form holds one SAML message of the allowed size, and keep nothing.
- Failure reasons quote values from messages shortened and with control characters escaped. `returnTo` and `RelayState` outside ASCII are percent-encoded.
- The application's metadata, signed when asked.
- `SamlLogin` and `SamlLogout` events, with `event.auth::<User>()` to log your own user in and out, and `SamlUser` with the NameID, multi-valued attributes by name and friendly name, the session index, the response's ID when the response is signed and, when asked, the raw XML.
- `laravel_saml::failure`, with the reason a login or logout failed.
- `laravel_saml::fake()` for your tests.
