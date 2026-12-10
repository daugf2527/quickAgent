#!/usr/bin/env python3
"""Multimodal RAG & Knowledge Graph Explorer local HTTP proxy for quickAgent bundled plugin `rag-explorer`.

Pure Python standard library (zero pip dependencies).
Proxies requests to `RAG_V2_BASE_URL` (default http://127.0.0.1:8082) and rewrites
internal `127.0.0.1:8082` evidence/image URLs into plugin-proxied relative paths so
any LAN browser accessing QuickAgent 9002 can load original PDF highlight crops and images.

Routes:
  GET  /health
  GET  /
  GET  /api/libraries
  POST /api/search          -> POST /api/v1/retriever (text + optional image_base64)
  POST /api/kg/subjects     -> POST /api/v1/kg/tools/search-subjects
  POST /api/kg/graph        -> POST /api/v1/kg/tools/query-graph
  GET  /api/outline         -> GET  /api/v1/documents/{doc_id}/outline?max_sections=80
  GET  /api/proxy/{path}    -> streams GET {RAG_V2_BASE_URL}/{path} (evidence crops, images)
"""

from __future__ import annotations

import json
import os
import re
import signal
import threading
import urllib.error
import urllib.parse
import urllib.request
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

PLUGIN_ROOT = Path(__file__).resolve().parent
PAGE_HTML_PATH = PLUGIN_ROOT / "page" / "index.html"

MAX_BODY_BYTES = 24 * 1024 * 1024  # 24 MB (allows base64-encoded query images)

_ALLOWED_PROXY_PREFIXES = (
    "/api/v1/documents/",
    "/api/v1/images/",
    "/api/v1/libraries",
)

_URL_RE = re.compile(r"^https?://[^/]+(/api/v1/.*)$")


def _rag_base_url() -> str:
    raw = (
        os.environ.get("RAG_V2_BASE_URL")
        or os.environ.get("ENG_14JU_RAG_V2_URL")
        or "http://127.0.0.1:8082"
    ).strip()
    return raw.rstrip("/")


def _rag_timeout_sec() -> int:
    raw = os.environ.get("RAG_EXPLORER_TIMEOUT_SEC", "60").strip()
    try:
        return max(5, min(300, int(raw)))
    except ValueError:
        return 60


def _rewrite_media_url(val: Any) -> Any:
    if not isinstance(val, str) or not val.strip():
        return val
    s = val.strip()
    if s.startswith("/api/v1/"):
        return "api/proxy" + s
    m = _URL_RE.match(s)
    if m:
        return "api/proxy" + m.group(1)
    return val


def _rewrite_retriever_payload(payload: Any) -> Any:
    if not isinstance(payload, dict):
        return payload
    for key in ("text_matches", "image_matches", "items", "results"):
        arr = payload.get(key)
        if not isinstance(arr, list):
            continue
        for item in arr:
            if not isinstance(item, dict):
                continue
            for url_field in (
                "evidence_image_url",
                "image_url",
                "thumbnail_url",
                "page_image_url",
            ):
                if url_field in item:
                    item[url_field] = _rewrite_media_url(item[url_field])
            meta = item.get("metadata")
            if isinstance(meta, dict):
                for url_field in ("evidence_image_url", "image_url"):
                    if url_field in meta:
                        meta[url_field] = _rewrite_media_url(meta[url_field])
    return payload


def _http_call(
    method: str,
    upstream_path: str,
    body_bytes: bytes | None = None,
    content_type: str | None = None,
) -> tuple[int, bytes, str]:
    url = _rag_base_url() + upstream_path
    headers: dict[str, str] = {"Accept": "*/*"}
    if content_type:
        headers["Content-Type"] = content_type
    api_key = os.environ.get("RAG_V2_API_KEY", "").strip()
    if api_key:
        headers["X-API-Key"] = api_key
    req = urllib.request.Request(url, data=body_bytes, headers=headers, method=method)
    try:
        with urllib.request.urlopen(req, timeout=_rag_timeout_sec()) as resp:
            ctype = resp.headers.get("Content-Type", "application/json; charset=utf-8")
            return resp.status, resp.read(), ctype
    except urllib.error.HTTPError as exc:
        ctype = exc.headers.get("Content-Type", "application/json; charset=utf-8") if exc.headers else "application/json; charset=utf-8"
        return exc.code, exc.read(), ctype
    except Exception as exc:
        err = json.dumps({"detail": f"无法连接知识库后端 ({url}): {exc}"}, ensure_ascii=False).encode("utf-8")
        return 502, err, "application/json; charset=utf-8"


class RagExplorerHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt: str, *args: Any) -> None:
        return

    def _send_bytes(self, status: int, body: bytes, content_type: str) -> None:
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)

    def _send_json(self, status: int, obj: Any) -> None:
        raw = json.dumps(obj, ensure_ascii=False).encode("utf-8")
        self._send_bytes(status, raw, "application/json; charset=utf-8")

    def _read_json_body(self) -> dict[str, Any] | None:
        try:
            length = int(self.headers.get("Content-Length", "0"))
        except ValueError:
            self._send_json(HTTPStatus.BAD_REQUEST, {"detail": "无效的 Content-Length"})
            return None
        if length <= 0 or length > MAX_BODY_BYTES:
            self._send_json(HTTPStatus.REQUEST_ENTITY_TOO_LARGE, {"detail": f"请求体大小超出限制 ({length} bytes)"})
            return None
        raw = self.rfile.read(length)
        try:
            data = json.loads(raw.decode("utf-8"))
        except Exception as exc:
            self._send_json(HTTPStatus.BAD_REQUEST, {"detail": f"JSON 解析失败: {exc}"})
            return None
        if not isinstance(data, dict):
            self._send_json(HTTPStatus.BAD_REQUEST, {"detail": "请求体必须为 JSON 对象"})
            return None
        return data

    def do_GET(self) -> None:
        parsed = urllib.parse.urlsplit(self.path)
        path = parsed.path

        if path == "/health":
            st, body, _ = _http_call("GET", "/healthz")
            upstream_ok = 200 <= st < 300
            if not upstream_ok:
                st2, _, _ = _http_call("GET", "/api/v1/libraries")
                upstream_ok = 200 <= st2 < 300
            self._send_json(
                200,
                {
                    "ok": True,
                    "service": "rag-explorer",
                    "rag_base_url": _rag_base_url(),
                    "upstream_ok": upstream_ok,
                },
            )
            return

        if path in ("/", "/index.html"):
            if not PAGE_HTML_PATH.is_file():
                self._send_json(404, {"detail": "page/index.html not found"})
                return
            self._send_bytes(200, PAGE_HTML_PATH.read_bytes(), "text/html; charset=utf-8")
            return

        if path == "/api/libraries":
            st, body, ctype = _http_call("GET", "/api/v1/libraries")
            if 200 <= st < 300:
                try:
                    payload = json.loads(body.decode("utf-8"))
                    if isinstance(payload, dict) and isinstance(payload.get("libraries"), dict):
                        inner = payload["libraries"]
                        if isinstance(inner.get("libraries"), list):
                            normalized = dict(inner)
                            normalized["libraries"] = inner["libraries"]
                            self._send_json(st, normalized)
                            return
                except Exception:
                    pass
            self._send_bytes(st, body, ctype)
            return

        if path == "/api/outline":
            qs = urllib.parse.parse_qs(parsed.query)
            doc_id = (qs.get("doc_id") or [""])[0].strip()
            if not doc_id or "/" in doc_id or ".." in doc_id:
                self._send_json(400, {"detail": "缺少合法的 doc_id"})
                return
            max_sec = (qs.get("max_sections") or ["80"])[0].strip()
            upstream = f"/api/v1/documents/{urllib.parse.quote(doc_id, safe='')}/outline?max_sections={urllib.parse.quote(max_sec, safe='')}"
            st, body, ctype = _http_call("GET", upstream)
            self._send_bytes(st, body, ctype)
            return

        if path.startswith("/api/proxy/"):
            sub_path = "/" + path[len("/api/proxy/"):].lstrip("/")
            if ".." in sub_path or not any(sub_path.startswith(p) for p in _ALLOWED_PROXY_PREFIXES):
                self._send_json(403, {"detail": f"不允许代理该路径: {sub_path}"})
                return
            upstream = sub_path + (f"?{parsed.query}" if parsed.query else "")
            st, body, ctype = _http_call("GET", upstream)
            self._send_bytes(st, body, ctype)
            return

        self._send_json(404, {"detail": f"未知路由: {path}"})

    def do_POST(self) -> None:
        parsed = urllib.parse.urlsplit(self.path)
        path = parsed.path

        if path == "/api/search":
            data = self._read_json_body()
            if data is None:
                return
            # Strip data-URL header if frontend passed data:image/...;base64,xxx
            img_b64 = data.get("image_base64")
            if isinstance(img_b64, str) and "," in img_b64 and img_b64.strip().lower().startswith("data:"):
                data["image_base64"] = img_b64.split(",", 1)[1].strip()
            st, body, ctype = _http_call(
                "POST",
                "/api/v1/retriever",
                json.dumps(data, ensure_ascii=False).encode("utf-8"),
                "application/json",
            )
            if 200 <= st < 300:
                try:
                    parsed_resp = json.loads(body.decode("utf-8"))
                    parsed_resp = _rewrite_retriever_payload(parsed_resp)
                    self._send_json(st, parsed_resp)
                    return
                except Exception:
                    pass
            self._send_bytes(st, body, ctype)
            return

        if path == "/api/kg/subjects":
            data = self._read_json_body()
            if data is None:
                return
            st, body, ctype = _http_call(
                "POST",
                "/api/v1/kg/tools/search-subjects",
                json.dumps(data, ensure_ascii=False).encode("utf-8"),
                "application/json",
            )
            self._send_bytes(st, body, ctype)
            return

        if path == "/api/kg/graph":
            data = self._read_json_body()
            if data is None:
                return
            st, body, ctype = _http_call(
                "POST",
                "/api/v1/kg/tools/query-graph",
                json.dumps(data, ensure_ascii=False).encode("utf-8"),
                "application/json",
            )
            self._send_bytes(st, body, ctype)
            return

        self._send_json(404, {"detail": f"未知路由: {path}"})


class RagExplorerHTTPServer(ThreadingHTTPServer):
    allow_reuse_address = True
    daemon_threads = True


def _parse_bind() -> tuple[str, int]:
    bind_env = os.environ.get("BIND", "").strip()
    if bind_env and ":" in bind_env:
        host, port_s = bind_env.rsplit(":", 1)
        return host.strip("[]") or "127.0.0.1", int(port_s)
    port_s = os.environ.get("PORT", "18769").strip()
    return "127.0.0.1", int(port_s)


def main() -> None:
    host, port = _parse_bind()
    server = RagExplorerHTTPServer((host, port), RagExplorerHandler)

    def _shutdown_handler(signum: int, _frame: Any) -> None:
        threading.Thread(target=server.shutdown, daemon=True).start()

    signal.signal(signal.SIGTERM, _shutdown_handler)
    signal.signal(signal.SIGINT, _shutdown_handler)
    try:
        server.serve_forever(poll_interval=0.25)
    finally:
        server.server_close()


if __name__ == "__main__":
    main()
