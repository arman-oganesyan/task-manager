/**
 * Format a usage ratio for display; null when the total is unknown, so the
 * caller shows its own "not available" label in the interface language.
 *
 * @param {number} used
 * @param {number} total
 * @returns {string | null}
 */
export function formatUsagePercentage(used, total) {
  if (total === 0) return null;
  return `${((used / total) * 100).toFixed(1)}%`;
}
