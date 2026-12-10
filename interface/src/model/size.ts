// A file's size as a person reads it, in French units.

export function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} o`;
  const [value, unit] = bytes < 1024 ** 2 ? [bytes / 1024, "Ko"] : [bytes / 1024 ** 2, "Mo"];
  return `${value.toLocaleString("fr-FR", { maximumFractionDigits: value < 10 ? 1 : 0 })} ${unit}`;
}
