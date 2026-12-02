export function unsafeCast(value: unknown): string {
  return (value as any).name;
}
