"""Exercise the local Gradio boundary without loading synthesis models."""
import asyncio
import os
import json
import threading
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import legacy_web_security
from tools.local_web_security import LocalWebGate, launch_token


class GateTests(unittest.IsolatedAsyncioTestCase):
    async def request(self, path="/config", method="GET", headers=None, body=b"", websocket=False, token="test-launch-secret"):
        self.reached = False

        async def inner(scope, receive, send):
            self.reached = True
            if websocket:
                await send({"type": "websocket.accept"})
            else:
                await send({"type": "http.response.start", "status": 200, "headers": []})
                await send({"type": "http.response.body", "body": b"protected"})

        gate = LocalWebGate(inner, token, 9872, "Access required", body_limit=128)
        events = []
        async def receive():
            return {"type": "http.request", "body": body}
        async def send(event):
            events.append(event)
        await gate({"type": "websocket" if websocket else "http", "path": path, "method": method,
                    "headers": headers if headers is not None else [(b"host", b"127.0.0.1:9872")]}, receive, send)
        return events

    async def test_no_route_exposes_gradio_without_the_launch_cookie(self):
        for path in ["/config", "/queue/join", "/file=private", "/api/predict", "/startup-events"]:
            response = await self.request(path)
            self.assertEqual(response[0]["status"], 401)
            self.assertFalse(self.reached)
        response = await self.request("/")
        self.assertEqual(response[0]["status"], 200)
        self.assertNotIn(b"test-launch-secret", response[1]["body"])
        self.assertIn(b"location.hash", response[1]["body"])
        self.assertIn(b"history.replaceState", response[1]["body"])

    async def test_host_and_origin_are_checked_even_with_valid_credentials(self):
        cookie = (b"cookie", b"gsv_legacy_9872=test-launch-secret")
        for headers in [[], [(b"host", b"attacker.invalid")], [(b"host", b"0.0.0.0:9872")],
                        [(b"host", b"127.0.0.1:9872"), (b"host", b"attacker.invalid")],
                        [(b"host", b"127.0.0.1:9872"), (b"origin", b"http://evil.invalid")]]:
            response = await self.request(headers=[*headers, cookie])
            self.assertEqual(response[0]["status"], 403)
            self.assertFalse(self.reached)

    async def test_exchange_sets_http_only_strict_cookie_and_unlocks_routes(self):
        response = await self.request("/_fabric_auth", "POST", [
            (b"host", b"127.0.0.1:9872"), (b"origin", b"http://127.0.0.1:9872"),
            (b"content-type", b"application/json")], b'{"token":"test-launch-secret"}')
        self.assertEqual(response[0]["status"], 204)
        cookie = dict(response[0]["headers"])[b"set-cookie"]
        self.assertIn(b"HttpOnly", cookie)
        self.assertIn(b"SameSite=Strict", cookie)
        response = await self.request(headers=[(b"host", b"127.0.0.1:9872"), (b"cookie", cookie.split(b";", 1)[0])])
        self.assertEqual(response[1]["body"], b"protected")
        self.assertTrue(self.reached)

    async def test_exchange_rejects_missing_origin_bad_token_type_and_oversize(self):
        good = [(b"host", b"127.0.0.1:9872"), (b"origin", b"http://127.0.0.1:9872"), (b"content-type", b"application/json")]
        for headers, body, status in [(good[:1] + good[2:], b"{}", 403), (good, b'{"token":"bad"}', 401),
                                      (good, b"[]", 401), (good, b"x" * 129, 413),
                                      (good[:2] + [(b"content-type", b"text/plain")], b"{}", 415)]:
            response = await self.request("/_fabric_auth", "POST", headers, body)
            self.assertEqual(response[0]["status"], status)

    async def test_websocket_and_previous_launch_cookie_fail_closed(self):
        self.assertEqual((await self.request(websocket=True))[0], {"type": "websocket.close", "code": 1008})
        headers = [(b"host", b"127.0.0.1:9872"), (b"cookie", b"gsv_legacy_9872=test-launch-secret")]
        self.assertEqual((await self.request(headers=headers, websocket=True))[0]["type"], "websocket.accept")
        self.assertEqual((await self.request(headers=headers, token="another-launch"))[0]["status"], 401)

    def test_tokens_are_random_per_launch_or_inherited_from_native_launcher(self):
        with patch.dict(os.environ, {}, clear=True):
            first, second = launch_token(), launch_token()
            self.assertEqual(len(first), 64)
            self.assertNotEqual(first, second)
        with patch.dict(os.environ, {"GSV_LEGACY_TOKEN": "native-launch-token"}):
            self.assertEqual(launch_token(), "native-launch-token")
            self.assertNotIn("GSV_LEGACY_TOKEN", os.environ)
            self.assertNotEqual(launch_token(), "native-launch-token")


class PayloadTests(unittest.TestCase):
    def setUp(self):
        # Gradio 4.44 initializes queue locks against the main thread's default
        # loop, as in a fresh standalone entrypoint. IsolatedAsyncioTestCase has
        # cleared that loop after the middleware tests above.
        self.loop = asyncio.new_event_loop()
        asyncio.set_event_loop(self.loop)

    def tearDown(self):
        self.loop.close()
        asyncio.set_event_loop(None)

    def test_launcher_binds_loopback_without_access_logs_and_opens_fragment_after_ready(self):
        import gradio as gr
        import uvicorn
        from tools.local_web_security import launch_local
        opened = threading.Event()
        configs = []
        urls = []
        class Server:
            def __init__(self, config):
                configs.append(config)
                self.started = True
                self.should_exit = False
            def run(self):
                assert opened.wait(2), "ready server must open its launch URL"
        def open_url(url):
            urls.append(url)
            opened.set()
        with patch.dict(os.environ, {"GSV_LEGACY_TOKEN": "test-ready-token"}), \
             patch.object(gr, "mount_gradio_app", return_value=object()), \
             patch.object(uvicorn, "Server", Server), \
             patch("tools.local_web_security.webbrowser.open", side_effect=open_url):
            launch_local(None, server_port=9872)
        self.assertEqual(configs[0].host, "127.0.0.1")
        self.assertFalse(configs[0].access_log)
        self.assertEqual(urls, ["http://127.0.0.1:9872/#token=test-ready-token"])
        with self.assertRaises(ValueError):
            launch_local(None, server_name="0.0.0.0", server_port=9872)

    def test_refresh_reapplies_and_checks_security_idempotently(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "tools").mkdir()
            (root / "tools/local_web_security.py").write_text("# helper\n")
            for rel, port in legacy_web_security.ENTRYPOINTS.items():
                path = root / rel
                path.parent.mkdir(exist_ok=True, parents=True)
                path.write_text(f'if __name__ == "__main__":\n    app.queue().launch(server_name="0.0.0.0", share=True, server_port={port})\n')
            self.assertTrue(legacy_web_security.check(root))
            legacy_web_security.apply(root)
            first = (root / "webui.py").read_bytes()
            legacy_web_security.apply(root)
            self.assertEqual(first, (root / "webui.py").read_bytes())
            self.assertEqual(legacy_web_security.check(root), [])

    def test_real_mounted_gradio_config_and_prediction_need_cookie(self):
        import gradio as gr
        from fastapi import FastAPI
        from fastapi.testclient import TestClient
        with gr.Blocks() as blocks:
            text = gr.Textbox()
            result = gr.Textbox()
            gr.Button().click(lambda value: value.upper(), text, result, api_name="predict")
        app = gr.mount_gradio_app(FastAPI(), blocks.queue(), path="/")
        secured = LocalWebGate(app, "test-integration-token", 9872, "Access required")
        with TestClient(secured, base_url="http://127.0.0.1:9872") as client:
            self.assertEqual(client.get("/config").status_code, 401)
            auth = client.post("/_fabric_auth", headers={"Origin": "http://127.0.0.1:9872"}, json={"token": "test-integration-token"})
            self.assertEqual(auth.status_code, 204)
            self.assertEqual(client.get("/config").status_code, 200)
            response = client.post("/api/predict", json={"data": ["hello"]})
            self.assertEqual(response.status_code, 200, response.text)
            self.assertEqual(response.json()["data"], ["HELLO"])
            joined = client.post("/queue/join", json={"data": ["queued"], "fn_index": 0, "session_hash": "test-session"})
            self.assertEqual(joined.status_code, 200, joined.text)
            events = client.get("/queue/data?session_hash=test-session")
            self.assertEqual(events.status_code, 200)
            messages = [json.loads(line[6:]) for line in events.text.splitlines() if line.startswith("data: ")]
            completed = next(message for message in messages if message["msg"] == "process_completed")
            self.assertEqual(completed["output"]["data"], ["QUEUED"])


if __name__ == "__main__":
    unittest.main()
