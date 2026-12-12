export type Lookbacks = { fastPeriod: number; slowPeriod: number }

export function validateLookbacks(fastPeriod?: number, slowPeriod?: number): Lookbacks | undefined {
  if (fastPeriod === undefined || slowPeriod === undefined
    || !Number.isInteger(fastPeriod) || !Number.isInteger(slowPeriod)
    || fastPeriod < 1 || fastPeriod >= slowPeriod || slowPeriod > 375) return undefined
  return { fastPeriod, slowPeriod }
}


export type CompiledBuild = {
  strategyVersion: string
  workerChecksum: string
  target: string
  toolchain?: string
  runtime: string
  protocol: number
}

export function compiledBuildLabel(build: CompiledBuild) {
  return `${build.strategyVersion} · ${build.workerChecksum.slice(0, 12)}`
}

export function fetchCompiledBuilds(signal: AbortSignal) {
  return fetch('/api/replays/compiled-builds', { cache: 'no-store', signal })
}
