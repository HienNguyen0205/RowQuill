import { numberText } from './gridModel';

export interface Decimal { units: bigint; scale: number }

export function decimalFromText(text: string): Decimal | undefined {
  if (text.length > 32768 || !numberText.test(text)) return undefined;
  const [mantissa, exponent = '0'] = text.toLowerCase().split('e');
  const [whole, fraction = ''] = mantissa.split('.');
  const scale = fraction.length - Number(exponent);
  if (!Number.isSafeInteger(scale) || Math.abs(scale) > 32768) return undefined;
  const units = BigInt(whole + fraction);
  return scale < 0 ? { units: units * 10n ** BigInt(-scale), scale: 0 } : { units, scale };
}

export function alignDecimal(left: Decimal, right: Decimal) {
  const scale = Math.max(left.scale, right.scale);
  return {
    left: left.units * 10n ** BigInt(scale - left.scale),
    right: right.units * 10n ** BigInt(scale - right.scale),
    scale,
  };
}

export function compareDecimal(left: Decimal, right: Decimal) {
  const aligned = alignDecimal(left, right);
  return aligned.left < aligned.right ? -1 : aligned.left > aligned.right ? 1 : 0;
}

export function decimalString({ units, scale }: Decimal) {
  const absolute = (units < 0n ? -units : units).toString().padStart(scale + 1, '0');
  const magnitude = scale ? absolute.slice(0, -scale) + '.' + absolute.slice(-scale).replace(/0+$/, '') : absolute;
  return (units < 0n ? '-' : '') + magnitude.replace(/\.$/, '');
}

export function averageDecimal(sum: Decimal, count: number) {
  return decimalString(averageDecimalValue(sum, count));
}

export function averageDecimalValue(sum: Decimal, count: number): Decimal {
  const scale = 6;
  const { left, right } = alignDecimal(sum, { units: BigInt(count), scale: 0 });
  const denominator = right;
  const numerator = left * 10n ** BigInt(scale);
  const remainder = numerator % denominator;
  const round = (remainder < 0n ? -remainder : remainder) * 2n >= denominator;
  return { units: numerator / denominator + (round ? (numerator < 0n ? -1n : 1n) : 0n), scale };
}
