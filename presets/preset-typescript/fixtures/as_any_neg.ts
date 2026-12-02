export function safeCast(value: unknown): string | undefined {
  if (typeof value === "object" && value !== null && "name" in value) {
    return String((value as { name: unknown }).name);
  }
  return undefined;
}
