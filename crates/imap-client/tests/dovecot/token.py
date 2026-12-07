"""Print an HS256 JWT that the Dovecot test server accepts for XOAUTH2.

Usage: python3 token.py <hmac-key-file> <user> [seconds-valid]
A negative validity gives an expired token.
"""
import base64, hashlib, hmac, json, sys, time

def b64(data: bytes) -> str:
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()

key = open(sys.argv[1], "rb").read()
user = sys.argv[2]
valid = int(sys.argv[3]) if len(sys.argv) > 3 else 30 * 24 * 3600
now = int(time.time())
header = {"alg": "HS256", "typ": "JWT"}
payload = {"sub": user, "iat": now - 60, "nbf": now - 60, "exp": now + valid}
signing_input = b64(json.dumps(header).encode()) + "." + b64(json.dumps(payload).encode())
signature = hmac.new(key, signing_input.encode(), hashlib.sha256).digest()
print(signing_input + "." + b64(signature))
