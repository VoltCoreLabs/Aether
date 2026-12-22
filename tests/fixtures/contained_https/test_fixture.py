"""Controller component checks; not a Servo, namespace or public-network result."""
import asyncio
import os
import subprocess
import sys
from pathlib import Path
import ssl
import stat
import tempfile
import unittest

from host import BODY, CONNECT, NAME, RESPONSE, Fixture, _certificate_chain, check_config, check_http, owned_socket_id

from inner import UDS, NativeEvidence, safe_guest_failure


class FixedEvidence(unittest.TestCase):
    def test_only_exact_driver_stages_survive(self):
        e = NativeEvidence()
        for line in (b"fixture-stage entry", b"fixture-stage document unsafe suffix",
                     b"Servo HTTPS: contained synthetic fixture failed: not an allowlisted reason"):
            e.record(line)
        self.assertEqual(e.phase, b"entry")
        self.assertEqual(e.failure, b"unavailable")
        e.record(b"fixture-stage request")
        e.record(b"Servo HTTPS: contained synthetic fixture failed: software surface unavailable")
        result = e.report("nonzero", 0, [])
        self.assertEqual(result, "guest failure: native rc=nonzero phase=request cause=surface ok=none ancillary=none")
        self.assertTrue(safe_guest_failure(result.encode()))
        for suffix in (b" unsafe suffix", b"\x00", b"\n", b"\r"):
            self.assertFalse(safe_guest_failure(result.encode() + suffix))
        self.assertFalse(safe_guest_failure(result.encode().replace(b"nonzero", b"91")))
        self.assertTrue(safe_guest_failure(e.report("zero", 2, [1 << 32]).encode()))
        self.assertTrue(safe_guest_failure(NativeEvidence().report("timeout", 1, [1, 2]).encode()))


class FixedMounts(unittest.TestCase):
    def test_only_socket_and_ca_files_may_be_mounted(self):
        sock, ca = Path("channel/relay.sock"), Path("ca.pem")
        endpoint = {"Destination": UDS, "Source": str(sock), "Type": "bind", "RW": False}
        public = {**endpoint, "Destination": "/fixture/ca.pem", "Source": str(ca)}
        cfg = {"Image": "test", "Config": {"User": "65534:65534"}, "Mounts": [endpoint, public],
               "HostConfig": {"NetworkMode": "none", "ReadonlyRootfs": True, "Privileged": False,
                              "CapDrop": ["ALL"], "SecurityOpt": ["no-new-privileges"]}}
        check_config(cfg, sock, ca, "test")
        for bad in ([{**endpoint, "Source": str(sock.parent), "Destination": "/fixture/channel"}, public],
                    [{**endpoint, "RW": True}, public], [endpoint, public, public]):
            with self.assertRaises(RuntimeError):
                check_config({**cfg, "Mounts": bad}, sock, ca, "test")

    @unittest.skipUnless(sys.platform == "linux", "POSIX directory modes and owner")
    def test_umask_keeps_host_parent_private_and_nonsockets_are_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            parent = Path(tmp) / "channel"
            mask = os.umask(0o077)
            try:
                parent.mkdir(mode=0o755)  # Former host directory never permitted guest traversal.
            finally:
                os.umask(mask)
            self.assertEqual(stat.S_IMODE(parent.lstat().st_mode), 0o700)
            sock = parent / "relay.sock"
            with self.assertRaises(FileNotFoundError):
                owned_socket_id(sock)
            sock.touch()
            with self.assertRaises(RuntimeError):
                owned_socket_id(sock)
            link = parent / "link"
            link.symlink_to(sock)
            with self.assertRaises(RuntimeError):
                owned_socket_id(link)


class FixedRequest(unittest.TestCase):
    def test_exact_anonymous_get(self):
        check_http(f"GET / HTTP/1.1\r\nHost: {NAME}\r\nAccept: text/html\r\n\r\n".encode())

    def test_other_inputs_refused(self):
        for first, host, header in (
            ("POST / HTTP/1.1", NAME, ""), ("GET /other HTTP/1.1", NAME, ""),
            ("GET / HTTP/1.1", "other.invalid", ""),
            ("GET / HTTP/1.1", NAME, "Cookie: fixture=1\r\n"),
            ("GET / HTTP/1.1", NAME, "Authorization: fixture\r\n"),
            ("GET / HTTP/1.1", NAME, "Host: other.invalid\r\n"),
            ("GET / HTTP/1.1", NAME, "Transfer-Encoding: chunked\r\n"),
        ):
            with self.subTest(first=first, host=host, header=header), self.assertRaises(ValueError):
                check_http(f"{first}\r\nHost: {host}\r\n{header}\r\n".encode())


@unittest.skipUnless(sys.platform == "linux", "only Linux exposes the guest descriptor table")
class Inheritance(unittest.TestCase):
    def test_check_is_before_loop_and_rejects_an_owned_inherited_fd(self):
        cwd = Path(__file__).parent
        check = "from inner import check_inherited_fds; check_inherited_fds()"
        self.assertEqual(subprocess.run([sys.executable, "-B", "-c", check], cwd=cwd,
                                        close_fds=True, capture_output=True).returncode, 0)
        read, write = os.pipe()
        try:
            self.assertNotEqual(subprocess.run([sys.executable, "-B", "-c", check], cwd=cwd,
                                               pass_fds=(read,), capture_output=True).returncode, 0)
        finally:
            os.close(read)
            os.close(write)
        loop = ("import asyncio\nfrom inner import check_inherited_fds\n"
                "async def runtime():\n    check_inherited_fds()\nasyncio.run(runtime())")
        self.assertNotEqual(subprocess.run([sys.executable, "-B", "-c", loop], cwd=cwd,
                                           close_fds=True, capture_output=True).returncode, 0)


class Transfer(unittest.IsolatedAsyncioTestCase):
    async def test_native_tls_through_the_one_fixture_connect(self):
        # The transport counterpart is real TLS on owned loopback; the client
        # here is the Python standard library, NOT the browser qualification.
        f = Fixture()
        with tempfile.TemporaryDirectory() as tmp:
            ca, cert, key = _certificate_chain(Path(tmp), contained_servo=True)
            server_ssl = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            server_ssl.load_cert_chain(cert, key)
            server_ssl.set_servername_callback(f.tls_name)
            client_ssl = ssl.create_default_context(cafile=str(ca))
            async with await asyncio.start_server(f.track(f.page), "127.0.0.1", 0, ssl=server_ssl) as page:
                f.port = page.sockets[0].getsockname()[1]
                async with await asyncio.start_server(f.track(f.connect), "127.0.0.1", 0) as proxy:
                    async with asyncio.timeout(7):
                        reader, writer = await asyncio.open_connection("127.0.0.1", proxy.sockets[0].getsockname()[1])
                        writer.write(CONNECT)
                        await writer.drain()
                        self.assertEqual(await reader.readuntil(b"\r\n\r\n"), b"HTTP/1.1 200 Connection Established\r\n\r\n")
                        await writer.start_tls(client_ssl, server_hostname=NAME)
                        writer.write(f"GET / HTTP/1.1\r\nHost: {NAME}\r\n\r\n".encode())
                        await writer.drain()
                        self.assertEqual(await reader.readexactly(len(RESPONSE)), RESPONSE)
                        self.assertIn(b"Aether Contained HTTPS", BODY)
                        writer.close()
                        await writer.wait_closed()
                        await f.page_ok.wait()
                        if f.active:
                            await asyncio.gather(*f.active)
                        self.assertFalse(f.failed)
                        self.assertEqual((f.connects, f.sni, f.gets), (1, 1, 1))

    async def test_another_authority_does_not_open_any_origin(self):
        f = Fixture()  # No origin is even created.
        async with await asyncio.start_server(f.track(f.connect), "127.0.0.1", 0) as proxy:
            reader, writer = await asyncio.open_connection("127.0.0.1", proxy.sockets[0].getsockname()[1])
            writer.write(CONNECT.replace(b"aether-fixture", b"second-fixture"))
            await writer.drain()
            self.assertEqual(await asyncio.wait_for(reader.read(1), timeout=1), b"")
            writer.close()
            await writer.wait_closed()
            self.assertTrue(f.failed)
            self.assertEqual((f.sni, f.gets), (0, 0))
