"""Extracts the example bodies of the implemented Toss operations into
rust/stock-broker-toss/tests/fixtures/*.json, each carrying its JSON pointer.

Usage: python -I -X utf8 make_fixtures.py <openapi.json> <asyncapi.json> <out dir>
"""
import json
import sys
from pathlib import Path

openapi_path, asyncapi_path, out_dir = sys.argv[1], sys.argv[2], Path(sys.argv[3])
spec = json.load(open(openapi_path, encoding="utf-8"))
aspec = json.load(open(asyncapi_path, encoding="utf-8"))
out_dir.mkdir(parents=True, exist_ok=True)


def esc(token):
    return token.replace("~", "~0").replace("/", "~1")


def resolve(ref):
    node = spec
    for part in ref.lstrip("#/").split("/"):
        node = node[part.replace("~1", "/").replace("~0", "~")]
    return node


OPS = [
    ("post", "/oauth2/token", "issue_oauth2_token"),
    ("get", "/api/v1/accounts", "get_accounts"),
    ("get", "/api/v1/holdings", "get_holdings"),
    ("get", "/api/v1/buying-power", "get_buying_power"),
    ("get", "/api/v1/sellable-quantity", "get_sellable_quantity"),
    ("get", "/api/v1/commissions", "get_commissions"),
    ("get", "/api/v1/orders", "get_orders"),
    ("get", "/api/v1/orders/{orderId}", "get_order"),
    ("post", "/api/v1/orders", "create_order"),
    ("post", "/api/v1/orders/{orderId}/modify", "modify_order"),
    ("post", "/api/v1/orders/{orderId}/cancel", "cancel_order"),
    ("post", "/api/v1/conditional-orders", "create_conditional_order"),
    ("get", "/api/v1/conditional-orders", "get_conditional_orders"),
    ("get", "/api/v1/conditional-orders/{conditionalOrderId}", "get_conditional_order"),
    ("delete", "/api/v1/conditional-orders/{conditionalOrderId}", "cancel_conditional_order"),
    ("post", "/api/v1/conditional-orders/{conditionalOrderId}/modify", "modify_conditional_order"),
    ("get", "/api/v1/price-limits", "get_price_limit"),
    ("get", "/api/v1/prices", "get_prices"),
    ("get", "/api/v1/orderbook", "get_orderbook"),
    ("get", "/api/v1/exchange-rate", "get_exchange_rate"),
]

SOURCE = "docs/research/2026-10-14-toss-openapi/openapi.json (OpenAPI 3.1.0, info.version {})".format(
    spec["info"]["version"]
)

for method, path, name in OPS:
    op = spec["paths"][path][method]
    op_ptr = "#/paths/{}/{}".format(esc(path), method)
    doc = {
        "source": SOURCE,
        "operation": op["operationId"],
        "method": method.upper(),
        "path": path,
        "requests": {},
        "responses": {},
    }
    body = op.get("requestBody")
    if body:
        for ctype, content in body.get("content", {}).items():
            base = "{}/requestBody/content/{}".format(op_ptr, esc(ctype))
            if "example" in content:
                doc["requests"]["example"] = {"pointer": base + "/example", "body": content["example"]}
            for ex_name, ex in (content.get("examples") or {}).items():
                doc["requests"][ex_name] = {
                    "pointer": "{}/examples/{}/value".format(base, esc(ex_name)),
                    "body": ex["value"],
                }
    for status, response in op.get("responses", {}).items():
        pointer_base = "{}/responses/{}".format(op_ptr, esc(status))
        if "$ref" in response:
            pointer_base = response["$ref"]
            response = resolve(response["$ref"])
        headers = {}
        for header_name, header in (response.get("headers") or {}).items():
            if "$ref" in header:
                header = resolve(header["$ref"])
            if "example" in header:
                value = header["example"]
                headers[header_name] = value if isinstance(value, str) else json.dumps(value)
        entries = {}
        content = (response.get("content") or {}).get("application/json")
        if content is not None:
            base = "{}/content/application~1json".format(pointer_base)
            if "example" in content:
                entries["example"] = {"pointer": base + "/example", "body": content["example"]}
            for ex_name, ex in (content.get("examples") or {}).items():
                if "$ref" in ex:
                    ex = resolve(ex["$ref"])
                entries[ex_name] = {
                    "pointer": "{}/examples/{}/value".format(base, esc(ex_name)),
                    "body": ex["value"],
                }
        for entry in entries.values():
            if headers:
                entry["headers"] = headers
        if not entries:
            # A status the spec documents without an example body (e.g. 204, or
            # a 4xx with a schema only): recorded so the test names it.
            entries["(no example)"] = {"pointer": pointer_base, "body": None}
            if headers:
                entries["(no example)"]["headers"] = headers
        doc["responses"][status] = entries
    (out_dir / "{}.json".format(name)).write_text(
        json.dumps(doc, ensure_ascii=False, indent=1) + "\n", encoding="utf-8"
    )

# AsyncAPI: the frames of the connection and realtime-order channels.
ASOURCE = "docs/research/2026-10-14-toss-openapi/asyncapi.json (AsyncAPI {}, info.version {})".format(
    aspec["asyncapi"], aspec["info"]["version"]
)
frames = {"source": ASOURCE, "frames": {}, "declarations": {}}
for channel_name, channel in aspec["channels"].items():
    for message_name, message in channel.get("messages", {}).items():
        for index, example in enumerate(message.get("examples", [])):
            pointer = "#/channels/{}/messages/{}/examples/{}/payload".format(
                esc(channel_name), esc(message_name), index
            )
            key = "{}.{}".format(channel_name, example.get("name", index))
            target = "declarations" if message_name == "declare" else "frames"
            frames[target][key] = {"pointer": pointer, "payload": example["payload"]}
(out_dir / "realtime.json").write_text(
    json.dumps(frames, ensure_ascii=False, indent=1) + "\n", encoding="utf-8"
)
print("written", len(OPS) + 1, "fixtures to", out_dir)
