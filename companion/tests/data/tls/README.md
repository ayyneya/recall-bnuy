Certificates for the tests of `src/http.rs`, which run a TLS server on this computer. They vouch for nothing:
two roots made for the tests, whose keys were thrown away, and one server certificate (for `localhost` and
`127.0.0.1`, signed by the first root) with its key. All run from 2020 to 2120.

| File | |
| --- | --- |
| `root.der` | The root that signed the server's certificate |
| `other-root.der` | A root that signed nothing |
| `server.der`, `server-key.der` | The server's certificate, and its key (PKCS#8) |

`make.py <folder>` makes them anew (Python with `cryptography`); new ones are as good as these.
