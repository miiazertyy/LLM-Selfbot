"""Sends what the SDKs of the models ask to contract.py's made-up internet, for panel.py and ai_python.py, and the pages it reads."""
import ipaddress
import os
import socket

import aiohttp
import anyio
import httpx
import requests.adapters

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
_ask = httpx.HTTPTransport.handle_request


def _goes(self, request):
    real = request.url
    request.url = httpx.URL(f"{WEB}/{real.host}{real.raw_path.decode()}") if real.scheme == "https" else real
    try:
        return _ask(self, request)
    finally:
        request.url = real

httpx.HTTPTransport.handle_request = _goes
_page = requests.adapters.HTTPAdapter.send


def _read(self, request, **more):
    real = request.url
    if real.startswith("https://"):
        request.url = f"{WEB}/{real[8:]}"
    try:
        return _page(self, request, **more)
    finally:
        request.url = real

requests.adapters.HTTPAdapter.send = _read
_picture = aiohttp.ClientSession.get


def _looks(self, url, **more):
    """The pictures it is sent a link of. Its own answer to a page is the same as the others get."""
    return _picture(self, f"{WEB}/{url[8:]}" if str(url).startswith("https://") else url, **more)

aiohttp.ClientSession.get = _looks
_look_up = socket.getaddrinfo


def _found(host, port, *a, **k):
    """Where a name is, as rust/src/http.rs has it in a test."""
    name = host.decode() if isinstance(host, bytes) else host or "localhost"
    try:
        ipaddress.ip_address(name)
        return _look_up(host, port, *a, **k)
    except ValueError:
        if name == "localhost":
            return _look_up(host, port, *a, **k)
    where = {"nowhere": [], "inside": ["10.0.0.7"], "half": ["93.184.216.34", "192.168.1.1"],
             # A mailbox's server that was only guessed: asked for as any other in Rust, and there is none by that name.
             "imap": []}.get(name.split(".")[0], ["93.184.216.34"])
    if not where:
        raise socket.gaierror(socket.EAI_NONAME, "not known")
    return [(socket.AF_INET, socket.SOCK_STREAM, 6, "", (w, port or 0)) for w in where]

socket.getaddrinfo = _found


async def _now(_seconds):
    """The SDKs wait between tries; what they do is the same without."""

anyio.sleep = _now
