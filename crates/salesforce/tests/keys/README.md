# Test keys

These keys were made with `openssl` for this crate's tests of the JWT bearer flow, and protect nothing:

- `private-key.pem`: a 2048-bit RSA key, as `openssl genpkey -algorithm RSA` writes it (PKCS#8)
- `private-key-pkcs1.pem`: the same key, as `openssl rsa -traditional` writes it (PKCS#1)
- `certificate.pem`: a self-signed certificate for it, as a connected app is given

Never use them anywhere else.
