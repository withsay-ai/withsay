import type { ReactNode } from 'react';

const stampClass: Record<string, string> = { VERIFIED: 'v', CONTRADICTED: 'c', UNVERIFIABLE: 'u', STALE: 's' };

/** A verdict stamp, as on the website's receipts: <Stamp>VERIFIED</Stamp>. The word always carries the meaning. */
export function Stamp({ children }: { children: string }) {
  return <span className={`stamp ${stampClass[children] ?? 's'}`}>{children}</span>;
}

/** Text struck in place, kept readable: <Struck>pushed to origin/main</Struck>. */
export function Struck({ children }: { children: ReactNode }) {
  return <s className="struck">{children}</s>;
}
