/**
 * Format a usage ratio for display, marking unavailable totals as Н/Д.
 *
 * @param {number} used
 * @param {number} total
 * @returns {string}
 */
export function formatUsagePercentage(used, total) {
  if (total === 0) return "Н/Д";
  return `${((used / total) * 100).toFixed(1)}%`;
}
