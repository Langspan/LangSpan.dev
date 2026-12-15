# Workspace coordination protocol 0.1

This package specifies local coordinator discovery. The keywords MUST, MUST NOT
and SHOULD have the meanings given in RFC 2119. The package is distributed
under the repository's [Apache-2.0 license](../../../LICENSE).

## Exchange

A client MUST send one UTF-8 JSON object per LF-terminated frame, at most
65,536 bytes including LF. A local IPC connection carries one exchange.
The `langspan wcp` stdio adapter accepts successive frames and forwards
requests to the local coordinator. An unterminated or oversized stdio frame
ends the adapter with an error.

```json
{"jsonrpc":"2.0","id":1,"method":"wcp/initialize","params":{"protocolVersion":"0.1"}}
```

A request MUST supply a string, number or null ID. A successful reply MUST
echo that ID and carry `result.structured.protocolVersion` equal to `"0.1"`.
A well-formed notification omits the ID and MUST receive no reply.
There are no defined server-to-client notification methods in this version.

Clients MUST read support from `result.structured.capabilities` for the
running coordinator. A value of `built` identifies an available binding in
the [bindings table](bindings.md). A value of `planned` supplies no operation.
Task and build leases are planned. When present, `conflicts.semantic` reports
direct-dependent blocking with `mode: "block"` and `maxHops: 1`.
Only `wcp/initialize` has a JSON-RPC request binding.

## Results and errors

Both `result` and `error.data` MUST contain a machine-readable `structured`
object, a nonempty plain-English `summary` of at most 512 UTF-8 bytes and
`door` equal to `"two-way"`. Clients SHOULD branch on structured fields.
The [JSON Schema](schema.json) describes each frame. Transport and summary
byte limits apply in addition to schema string-length limits.

| Code | Message | When returned |
| --- | --- | --- |
| -32700 | PARSE_ERROR | A complete stdio line contains invalid JSON. |
| -32600 | INVALID_REQUEST | Invalid WCP envelope or reply too large to encode. |
| -32601 | METHOD_NOT_FOUND | An identified request names an unknown method. |
| -32602 | INVALID_PARAMS | Discovery lacks a string protocolVersion. |
| -32603 | INTERNAL_ERROR | The stdio adapter cannot obtain a matching coordinator reply. |
| -32004 | UNSUPPORTED_VERSION | The requested string version differs from "0.1". |

The unsupported-version error MUST include `error.data.structured.protocolVersion`
with the supported string. The other errors carry an empty structured object.
Parse and invalid-request errors use a null ID.
