import ast


def parse_user_literal(raw: str):
    return ast.literal_eval(raw)
