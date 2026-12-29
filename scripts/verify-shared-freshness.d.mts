export interface FreshnessVerdict {
  ok: boolean;
  files?: number;
  findings: string[];
}
export function verifySharedFreshness(
  root: string,
  options?: { compiler?: string },
): FreshnessVerdict;
