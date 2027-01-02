import { alignDecimal, compareDecimal, decimalFromText, decimalString, type Decimal } from './decimal';
import type { Scalar } from './gridModel';

export interface ColumnProfile {
  nulls: number;
  distinct: number;
  duplicates: number;
  excluded: number;
  min?: string;
  max?: string;
  top: { value: string; count: number }[];
  histogram: { start: string; end: string; count: number; inclusiveEnd: boolean }[];
  outliers: string[];
  fences?: { lower: string; upper: string };
}

function quartile(numbers: readonly { decimal: Decimal }[], fraction: 1 | 3): Decimal {
  const position = (numbers.length - 1) * fraction;
  const index = Math.floor(position / 4);
  const portion = BigInt(position % 4);
  if (!portion) return numbers[index].decimal;
  const { left, right, scale } = alignDecimal(numbers[index].decimal, numbers[index + 1].decimal);
  return { units: (left * (4n - portion) + right * portion) * 25n, scale: scale + 2 };
}

function distribution(numbers: readonly { original: string; decimal: Decimal }[]) {
  const min = numbers[0].decimal, max = numbers.at(-1)!.decimal;
  const { left, right, scale } = alignDecimal(min, max);
  if (left === right) {
    const value = decimalString(min);
    return [{ start: value, end: value, count: numbers.length, inclusiveEnd: true }];
  }
  const span = right - left;
  const boundary = (i: number) => decimalString({ units: left * 10n + span * BigInt(i), scale: scale + 1 });
  const counts = Array<number>(10).fill(0);
  const range = { units: span, scale };
  for (const { decimal } of numbers) {
    const offset = alignDecimal(decimal, min);
    const aligned = alignDecimal({ units: offset.left - offset.right, scale: offset.scale }, range);
    const i = Number(aligned.left * 10n / aligned.right);
    counts[Math.min(9, i)]++;
  }
  return counts.map((count, index) => ({ start: boundary(index), end: boundary(index + 1), count, inclusiveEnd: index === 9 }));
}

export function profileColumn(values: readonly Scalar[]): ColumnProfile {
  let nulls = 0, excluded = 0, nonNulls = 0;
  let minText: string | undefined, maxText: string | undefined;
  const frequencies = new Map<string, number>();
  const numbers: { original: string; decimal: Decimal }[] = [];
  for (const value of values) {
    if (value === null) { nulls++; continue; }
    if (typeof value !== 'string') { excluded++; continue; }
    nonNulls++;
    frequencies.set(value, (frequencies.get(value) ?? 0) + 1);
    if (minText === undefined || value < minText) minText = value;
    if (maxText === undefined || value > maxText) maxText = value;
    const decimal = decimalFromText(value);
    if (decimal) numbers.push({ original: value, decimal });
  }
  numbers.sort((a, b) => compareDecimal(a.decimal, b.decimal));
  const numericOnly = numbers.length > 0 && numbers.length === nonNulls;
  const top = [...frequencies.entries()].sort((a, b) => b[1] - a[1]).slice(0, 10).map(([value, count]) => ({ value, count }));
  const histogram = numbers.length ? distribution(numbers) : [];
  const result: ColumnProfile = {
    nulls, distinct: frequencies.size, duplicates: nonNulls - frequencies.size, excluded,
    min: numericOnly ? numbers[0].original : minText, max: numericOnly ? numbers.at(-1)!.original : maxText,
    top, histogram, outliers: [],
  };
  if (numbers.length < 4) return result;
  const { left, right, scale } = alignDecimal(quartile(numbers, 1), quartile(numbers, 3));
  const fence = (right - left) * 15n;
  const lower = { units: left * 10n - fence, scale: scale + 1 };
  const upper = { units: right * 10n + fence, scale: scale + 1 };
  result.fences = { lower: decimalString(lower), upper: decimalString(upper) };
  result.outliers = [...new Set(numbers.filter(({ decimal }) => compareDecimal(decimal, lower) < 0 || compareDecimal(decimal, upper) > 0)
    .map(({ original }) => original))];
  return result;
}
