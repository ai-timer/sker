import pickle


def decode_payload(blob: bytes):
    return pickle.loads(blob)
