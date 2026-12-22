export interface LatestGuard {
  begin(): number;
  invalidate(): void;
  isCurrent(token: number): boolean;
}

export function createLatestGuard(): LatestGuard {
  let current = 0;
  return {
    begin: () => ++current,
    invalidate: () => {
      current += 1;
    },
    isCurrent: (token) => token === current,
  };
}
