"""Independent HTTP/3 client for the optional Product OS integration test."""

import asyncio
import os
import ssl
import sys

from aioquic.asyncio import QuicConnectionProtocol, connect
from aioquic.h3.connection import H3Connection
from aioquic.h3.events import DataReceived, HeadersReceived
from aioquic.quic.configuration import QuicConfiguration
from aioquic.quic.events import ProtocolNegotiated


class Client(QuicConnectionProtocol):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.http = None
        self.events = asyncio.Queue()
        self.pending = []

    def quic_event_received(self, event):
        if isinstance(event, ProtocolNegotiated):
            self.http = H3Connection(self._quic)
        if self.http:
            for item in self.http.handle_event(event):
                self.events.put_nowait(item)

    def request(self, method, path, extra=(), end=False):
        stream = self._quic.get_next_available_stream_id()
        self.http.send_headers(stream, [
            (b":method", method), (b":scheme", b"https"),
            (b":authority", b"localhost"), (b":path", path), *extra
        ], end_stream=end)
        self.transmit()
        return stream

    async def event(self, kind, stream):
        while True:
            for index, item in enumerate(self.pending):
                if isinstance(item, kind) and item.stream_id == stream:
                    return self.pending.pop(index)
            item = await asyncio.wait_for(self.events.get(), 10)
            self.pending.append(item)

    def data(self, stream, data, end=False):
        self.http.send_data(stream, data, end_stream=end)
        self.transmit()


async def main(port):
    config = QuicConfiguration(
        is_client=True, alpn_protocols=["h3"], server_name="localhost",
        verify_mode=ssl.CERT_REQUIRED,
        cadata=os.environ["PRODUCT_OS_TEST_CERT_PEM"].encode(),
    )
    async with connect("127.0.0.1", port, configuration=config, create_protocol=Client) as client:
        stream = client.request(b"GET", b"/hello", end=True)
        assert dict((await client.event(HeadersReceived, stream)).headers)[b":status"] == b"200"
        assert (await client.event(DataReceived, stream)).data == b"hello"
        stream = client.request(b"POST", b"/stream")
        assert dict((await client.event(HeadersReceived, stream)).headers)[b":status"] == b"103"
        assert dict((await client.event(HeadersReceived, stream)).headers)[b":status"] == b"200"
        client.data(stream, b"early")
        assert (await client.event(DataReceived, stream)).data == b"early"
        client.http.send_headers(stream, [(b"x-check", b"done")], end_stream=True)
        client.transmit()
        assert dict((await client.event(HeadersReceived, stream)).headers)[b"x-check"] == b"done"
        if os.environ.get("PRODUCT_OS_TEST_WS") == "1":
            stream = client.request(b"CONNECT", b"/socket", [
                (b":protocol", b"websocket"), (b"sec-websocket-version", b"13")
            ])
            assert dict((await client.event(HeadersReceived, stream)).headers)[b":status"] == b"200"
            client.data(stream, b"\x81\x85\x01\x02\x03\x04igohn")
            assert (await client.event(DataReceived, stream)).data == b"\x81\x05hello"
            client.data(stream, b"\x88\x80\x01\x02\x03\x04", end=True)
            assert (await client.event(DataReceived, stream)).data == b"\x88\x00"


if __name__ == "__main__":
    asyncio.run(main(int(sys.argv[1])))
