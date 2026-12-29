function cell(value: string): string {
  // Neutralise spreadsheet formula injection and quote anything with separators.
  const safe = /^[=+\-@\t\r]/.test(value) ? `'${value}` : value;
  return /[",\n\r]/.test(safe) ? `"${safe.replaceAll('"', '""')}"` : safe;
}

export function toCsv(rows: readonly { id: bigint; muxedAddress: string }[]): string {
  return ["id,address", ...rows.map((row) => `${cell(row.id.toString())},${cell(row.muxedAddress)}`)].join("\n");
}
