"""Exercise the example through network connections to a running container."""
import base64
import hashlib
import http.client
import json
import socket
import ssl
import sys
import time


def request(connection, method, path, body=None):
    headers = {"Content-Type": "application/json"} if body is not None else {}
    connection.request(method, path, body, headers)
    response = connection.getresponse()
    payload = response.read()
    assert response.status == 200, (path, response.status, payload)
    return payload


def check(port, cert):
    context = ssl.create_default_context(cafile=cert) if cert else None
    connection = (
        http.client.HTTPSConnection("localhost", port, context=context, timeout=4)
        if context
        else http.client.HTTPConnection("localhost", port, timeout=4)
    )
    deadline = time.monotonic() + 15
    while True:
        try:
            assert request(connection, "GET", "/") == b"chun api"
            break
        except (ConnectionError, TimeoutError, ssl.SSLEOFError):
            connection.close()
            if time.monotonic() >= deadline:
                raise
            time.sleep(0.1)
    for count in (1, 2):
        result = json.loads(request(connection, "POST", "/visit/Chez", '{"message":"hi"}'))
        assert result == {"name": "Chez", "message": "hi", "visits": count}, result
    if context:
        result = json.loads(request(connection, "GET", "/relay"))
        assert result == {"status": 200, "body": "HTTPS upstream"}, result
    connection.close()
    check_websocket(port, context)


def check_websocket(port, context):
    stream = socket.create_connection(("localhost", port), timeout=4)
    if context:
        stream = context.wrap_socket(stream, server_hostname="localhost")
    with stream, stream.makefile("rb") as source:
        key = "dGhlIHNhbXBsZSBub25jZQ=="
        stream.sendall(
            (
                "GET /chat HTTP/1.1\r\nHost: localhost\r\n"
                "Connection: Upgrade\r\nUpgrade: websocket\r\n"
                f"Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
            ).encode("ascii")
        )
        assert source.readline() == b"HTTP/1.1 101 Switching Protocols\r\n"
        headers = {}
        for line in iter(source.readline, b"\r\n"):
            assert line, "server closed during the handshake"
            name, value = line.split(b":", 1)
            headers[name.lower()] = value.strip()
        guid = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
        accept = base64.b64encode(hashlib.sha1((key + guid).encode("ascii")).digest())
        assert headers[b"sec-websocket-accept"] == accept
        message = b"hello"
        mask = bytes([42, 8, 21, 7])
        stream.sendall(
            bytes([0x81, 0x80 | len(message)])
            + mask
            + bytes(value ^ mask[index % 4] for index, value in enumerate(message))
        )
        assert source.read(2) == bytes([0x81, len(message)])
        assert source.read(len(message)) == message


if __name__ == "__main__":
    check(int(sys.argv[1]), sys.argv[2] if len(sys.argv) == 3 else None)
