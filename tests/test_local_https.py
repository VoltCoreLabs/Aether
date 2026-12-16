import http.client
import socket
import ssl
import time
import unittest
from contextlib import ExitStack, closing

from fixtures.local_https import LocalHttps, local_https


def client(fixture: LocalHttps, *, trust_fixture_ca: bool) -> http.client.HTTPSConnection:
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    context.verify_flags |= ssl.VERIFY_X509_STRICT
    if trust_fixture_ca:
        context.load_verify_locations(cafile=str(fixture.ca_pem))
    return http.client.HTTPSConnection(
        fixture.host, fixture.port, timeout=3, context=context
    )


class LocalHttpsTests(unittest.TestCase):
    def test_client_requires_explicit_fixture_trust(self):
        with local_https() as fixture:
            self.assertEqual(fixture.host, "127.0.0.1")
            self.assertEqual(fixture.url, f"https://127.0.0.1:{fixture.port}/")
            with closing(client(fixture, trust_fixture_ca=True)) as connection:
                connection.request("GET", "/")
                with connection.getresponse() as response:
                    self.assertEqual(response.status, 200)
                    self.assertEqual(
                        response.getheader("Content-Type"), "text/html; charset=utf-8"
                    )
                    self.assertIn(b"<title>Aether Local HTTPS</title>", response.read())

            # A separate client checks the same server with no fixture CA.
            with closing(client(fixture, trust_fixture_ca=False)) as connection:
                with self.assertRaises(ssl.SSLCertVerificationError):
                    connection.request("GET", "/")

    def test_context_exception_cleans_certificate_files_and_releases_port(self):
        with self.assertRaisesRegex(ValueError, "fixture scope exited"):
            with local_https() as fixture:
                self.assertTrue(fixture.ca_pem.is_file())
                self.assertEqual(list(fixture.ca_pem.parent.glob("*.key")), [])
                raise ValueError("fixture scope exited")

        self.assertFalse(fixture.ca_pem.parent.exists())
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as replacement:
            replacement.bind((fixture.host, fixture.port))

    def test_shutdown_closes_a_verified_idle_client(self):
        with ExitStack() as clients:
            with local_https() as fixture:
                connection = clients.enter_context(closing(client(fixture, trust_fixture_ca=True)))
                connection.connect()
                started = time.monotonic()

            self.assertLess(time.monotonic() - started, 5)
            self.assertFalse(fixture.ca_pem.parent.exists())
            self.assertEqual(connection.sock.recv(1), b"")


if __name__ == "__main__":
    unittest.main()
