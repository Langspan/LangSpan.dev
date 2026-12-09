import re

from ._common import _pattern_ratchet_failures

NETWORK_SERVER_OWNERS = ("src/dashboard.rs", "src/daemon/websocket.rs")
_NETWORK_OUTBOUND = re.compile(r"\bTcpStream\s*::\s*connect(?:_timeout)?\s*\(|\bUdpSocket\b|\bToSocketAddrs\b")
_NETWORK_SERVER = re.compile(r"\b(?:TcpListener|TcpStream)\b")


def network_failures(ws):
    return _pattern_ratchet_failures(
        ws,
        _NETWORK_OUTBOUND,
        (),
        None,
        "outbound network socket API",
        "Remove outbound network or datagram socket calls; LangSpan makes no telemetry or undocumented network calls",
    ) + _pattern_ratchet_failures(
        ws,
        _NETWORK_SERVER,
        NETWORK_SERVER_OWNERS,
        None,
        "network socket API",
        "Keep TCP listeners inside the documented loopback servers (src/dashboard.rs, src/daemon/websocket.rs)",
    )


def run(ws, root):
    return network_failures(ws), []
