/** A new machine key: 256 random bits, recognisable by its prefix. */
export function newMachineKey(): string {
  const bytes = new Uint8Array(32);
  crypto.getRandomValues(bytes);
  return `ct_${Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("")}`;
}
