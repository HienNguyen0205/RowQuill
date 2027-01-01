import type { Scalar } from './gridModel';
import { alignDecimal, averageDecimal, decimalFromText, decimalString } from './decimal';

export function summarize(values: Iterable<Scalar>) {
  let cells = 0, count = 0, nulls = 0, numbers = 0;
  let sum = { units: 0n, scale: 0 };
  let min: ReturnType<typeof decimalFromText>;
  let max: ReturnType<typeof decimalFromText>;
  for (const value of values) {
    cells++;
    if (value === null) { nulls++; continue; }
    if (typeof value !== 'string') { if (value.kind === 'binary') count++; continue; }
    count++;
    const number = decimalFromText(value);
    if (!number) continue;
    numbers++;
    const aligned = alignDecimal(sum, number);
    sum = { units: aligned.left + aligned.right, scale: aligned.scale };
    if (!min || compare(number, min) < 0) min = number;
    if (!max || compare(number, max) > 0) max = number;
  }
  return { cells, count, nulls, numbers, sum: numbers ? decimalString(sum) : null,
    avg: numbers ? averageDecimal(sum, numbers) : null, min: min && decimalString(min), max: max && decimalString(max) };
}

function compare(left: NonNullable<ReturnType<typeof decimalFromText>>, right: NonNullable<ReturnType<typeof decimalFromText>>) {
  const aligned = alignDecimal(left, right);
  return aligned.left < aligned.right ? -1 : aligned.left > aligned.right ? 1 : 0;
}
