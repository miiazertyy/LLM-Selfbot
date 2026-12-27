"""Sends what the SDKs of the models ask to contract.py's made-up internet, for panel.py and ai_python.py."""
import os

import anyio
import httpx

WEB = os.environ["LLMSELFBOT_WEB_AT"]
_send = httpx.AsyncHTTPTransport.handle_async_request


async def _there(self, request):
    real = request.url
    request.url = httpx.URL(f"{WEB}/{real.host}{real.raw_path.decode()}") if real.scheme == "https" else real
    try:
        return await _send(self, request)
    finally:
        request.url = real

httpx.AsyncHTTPTransport.handle_async_request = _there


async def _now(_seconds):
    """The SDKs wait between tries; what they do is the same without."""

anyio.sleep = _now
