"""Authenticated loopback launcher for both legacy Gradio interfaces."""
from __future__ import annotations

import hmac
import html
import json
import os
import secrets
import threading
import time
import webbrowser
from http.cookies import SimpleCookie, CookieError

LOOPBACK = "127.0.0.1"
DEFAULT_AUTH_BODY_BYTES = 4096
DEFAULT_BROWSER_WAIT_SECONDS = 120
DEFAULT_BROWSER_POLL_SECONDS = 0.1


def positive_setting(name, default, convert=int):
    try:
        value = convert(os.environ.get(name, default))
        return value if value > 0 else default
    except (ValueError, TypeError):
        return default


def launch_token():
    # Consume native handoff so a WebUI-spawned child gets its own fresh token.
    return os.environ.pop("GSV_LEGACY_TOKEN", None) or secrets.token_hex(32)


class LocalWebGate:
    """Check all HTTP/WS requests, including files and queues, before Gradio.

    The fragment secret is exchanged for an HttpOnly per-port cookie. It never
    appears in request URLs or access logs.
    """
    def __init__(self, app, token, port, message, body_limit=None):
        self.app = app
        self.token = token
        self.host = f"{LOOPBACK}:{port}"
        self.origin = f"http://{self.host}"
        self.cookie = f"gsv_legacy_{port}"
        self.message = message
        self.body_limit = body_limit or positive_setting("GSV_LEGACY_AUTH_BODY_BYTES", DEFAULT_AUTH_BODY_BYTES)

    async def respond(self, send, status, body=b"", headers=()):
        await send({"type": "http.response.start", "status": status, "headers": [
            (b"cache-control", b"no-store"), (b"referrer-policy", b"no-referrer"),
            (b"x-content-type-options", b"nosniff"), *headers,
        ]})
        await send({"type": "http.response.body", "body": body})

    def bootstrap(self):
        message = html.escape(self.message)
        return ("<!doctype html><meta charset=utf-8><p>" + message + "</p><script>"
                "(async()=>{const token=new URLSearchParams(location.hash.slice(1)).get('token');"
                "history.replaceState(null,'',location.pathname);if(!token)return;"
                "try{const r=await fetch('/_fabric_auth',{method:'POST',headers:{'Content-Type':'application/json'},"
                "body:JSON.stringify({token})});if(r.ok)location.replace('/');}catch{}})();</script>").encode("utf-8")

    async def __call__(self, scope, receive, send):
        if scope["type"] not in ("http", "websocket"):
            return await self.app(scope, receive, send)
        headers = scope.get("headers", [])
        values = lambda name: [v for k, v in headers if k.lower() == name]
        hosts = values(b"host")
        origins = values(b"origin")
        valid_host = hosts == [self.host.encode("ascii")]
        valid_origin = not origins or origins == [self.origin.encode("ascii")]
        if not valid_host or not valid_origin:
            if scope["type"] == "websocket":
                return await send({"type": "websocket.close", "code": 1008})
            return await self.respond(send, 403)

        if scope["type"] == "http" and scope["path"] == "/_fabric_auth":
            if scope["method"] != "POST" or origins != [self.origin.encode("ascii")]:
                return await self.respond(send, 403)
            types = values(b"content-type")
            if len(types) != 1 or types[0].split(b";", 1)[0].strip().lower() != b"application/json":
                return await self.respond(send, 415)
            body = bytearray()
            while True:
                event = await receive()
                if event["type"] != "http.request":
                    return
                body.extend(event.get("body", b""))
                if len(body) > self.body_limit:
                    return await self.respond(send, 413)
                if not event.get("more_body", False):
                    break
            try:
                supplied = json.loads(body).get("token")
                valid = isinstance(supplied, str) and hmac.compare_digest(supplied.encode(), self.token.encode())
            except (ValueError, AttributeError, UnicodeError):
                valid = False
            if not valid:
                return await self.respond(send, 401)
            cookie = f"{self.cookie}={self.token}; HttpOnly; SameSite=Strict; Path=/"
            return await self.respond(send, 204, headers=[(b"set-cookie", cookie.encode("ascii"))])

        authenticated = False
        cookies = values(b"cookie")
        if len(cookies) == 1:
            try:
                parsed = SimpleCookie()
                parsed.load(cookies[0].decode("ascii"))
                supplied = parsed[self.cookie].value if self.cookie in parsed else ""
                authenticated = hmac.compare_digest(supplied.encode(), self.token.encode())
            except (CookieError, UnicodeError):
                pass
        if not authenticated:
            if scope["type"] == "websocket":
                return await send({"type": "websocket.close", "code": 1008})
            if scope["method"] == "GET" and scope["path"] == "/":
                return await self.respond(send, 200, self.bootstrap(), [
                    (b"content-type", b"text/html; charset=utf-8"),
                    (b"content-security-policy", b"default-src 'none'; script-src 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'"),
                ])
            return await self.respond(send, 401)
        return await self.app(scope, receive, send)


def launch_local(blocks, *, server_name=LOOPBACK, server_port, inbrowser=True):
    import gradio as gr
    import uvicorn
    from fastapi import FastAPI

    if server_name != LOOPBACK:
        raise ValueError("Legacy interfaces must bind to loopback")
    token = launch_token()
    message = os.environ.get("GSV_LEGACY_AUTH_MESSAGE", "")
    app = gr.mount_gradio_app(FastAPI(docs_url=None, redoc_url=None, openapi_url=None), blocks, path="/")
    secured = LocalWebGate(app, token, server_port, message)
    server = uvicorn.Server(uvicorn.Config(secured, host=LOOPBACK, port=server_port, access_log=False))
    if inbrowser:
        def open_when_ready():
            deadline = time.monotonic() + positive_setting("GSV_LEGACY_BROWSER_WAIT_SECONDS", DEFAULT_BROWSER_WAIT_SECONDS, float)
            interval = positive_setting("GSV_LEGACY_BROWSER_POLL_SECONDS", DEFAULT_BROWSER_POLL_SECONDS, float)
            while not server.started and not server.should_exit and time.monotonic() < deadline:
                time.sleep(interval)
            if server.started:
                webbrowser.open(f"http://{LOOPBACK}:{server_port}/#token={token}")
        threading.Thread(target=open_when_ready, daemon=True).start()
    server.run()
