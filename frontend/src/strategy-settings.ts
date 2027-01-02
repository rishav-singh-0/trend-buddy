export type Parameters = Record<string, number>
export type Field = {
  key: string
  label: string
  unit: string
  default: number
  min: number
  max: number
  integer: boolean
  advanced: boolean
}
export const timeframes = ['1m', '5m', '15m', '1h', '1d', '1w'] as const
export type Timeframe = typeof timeframes[number]
export type Metadata = {
  instruments: string[]
  directions: string[]
  horizons: string[]
  signalTimeframes: Timeframe[]
  runTimeframes: Timeframe[] | null
  marketCaps: string[]
  tags: string[]
}
export type Definition = {
  id: string
  label: string
  version: number
  summary: string
  requires: string
  metadata?: Metadata
  fields: Field[]
  fixedSymbol: string | null
  constraints: [lower: string, gap: number, upper: string][]
  strictConstraints: [lower: string, upper: string][]
  research: boolean
}
export type Catalog = { strategies: Definition[]; defaultPreset: string }
export type Preset = { name: string; parameters: Parameters }

export function validateParameters(definition: Definition, values: Partial<Parameters>): Parameters | undefined {
  const result: Parameters = {}
  for (const field of definition.fields) {
    const value = values[field.key]
    if (value === undefined || !Number.isFinite(value) || value < field.min || value > field.max
      || (field.integer && !Number.isInteger(value))) return undefined
    result[field.key] = value
  }
  if (definition.constraints.some(([lower, gap, upper]) => result[lower] + gap > result[upper])
    || definition.strictConstraints.some(([lower, upper]) => result[lower] >= result[upper])) return undefined
  return result
}
