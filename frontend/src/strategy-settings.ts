export type Lookbacks = { fastPeriod: number; slowPeriod: number }

export function validateLookbacks(fastPeriod?: number, slowPeriod?: number): Lookbacks | undefined {
  if (fastPeriod === undefined || slowPeriod === undefined
    || !Number.isInteger(fastPeriod) || !Number.isInteger(slowPeriod)
    || fastPeriod < 1 || fastPeriod >= slowPeriod || slowPeriod > 375) return undefined
  return { fastPeriod, slowPeriod }
}
