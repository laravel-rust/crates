# Test keys

`test-key.pem` is an RSA private key made for this crate's tests with `openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048`, in PKCS#8, as Google writes the `private_key` of a service account's JSON key. It has never been registered with Google, and belongs to no account.

`public-key.pem` is its public half, which the tests and the local stand-in use to check the signatures of the assertions the crate sends.

No service account's JSON key is kept here. The tests make one when they run, from `test-key.pem` and made-up values (`sheets-tests@example.test`, the key ID `test-key-1`). Where a test needs it in a file, the file is written outside the crate: the unit tests write a temporary file and remove it, and the package's tests write `storage/app/google-service-account.json` in an application directory of their own under Cargo's directory for tests' files (`CARGO_TARGET_TMPDIR`).

`authorized-user.json` is in the format of Google's application default credentials for a user, with made-up values.

Don't use these files for anything else.
