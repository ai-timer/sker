import json


def decode_payload(blob: bytes):
    return json.loads(blob.decode("utf-8"))
