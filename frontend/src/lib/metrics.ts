// Prometheus text-format parser + summary used by Overview and Activity.
// Parsing lives on the client by design (the backend only exposes the raw
// exposition text at /api/v1/admin/metrics).

export interface MetricSample {
  name: string
  labels: Record<string, string>
  value: number
}

export interface MetricFamily {
  name: string
  help: string
  type: string
  samples: MetricSample[]
}

export interface ProviderCallStat {
  provider: string
  outcome: string
  count: number
}

export interface LatencyBucket {
  le: number | '+Inf'
  count: number
}

export interface MetricsSummary {
  requests: number
  errors: number
  cacheHits: number
  errorRate: number
  cacheHitRate: number | null
  providerCalls: ProviderCallStat[]
  latency: {
    buckets: LatencyBucket[]
    sum: number
    count: number
    p50: number | null
    p95: number | null
    p99: number | null
  }
}

const SAMPLE_RE = /^([a-zA-Z_:][a-zA-Z0-9_:]*)(\{[^}]*\})?\s+([^\s]+)(\s+[^\s]+)?$/
const LABEL_RE = /([a-zA-Z_][a-zA-Z0-9_]*)="((?:[^"\\]|\\.)*)"/g
const SAMPLE_SUFFIXES = ['_bucket', '_sum', '_count', '_total']

function parseLabels(raw: string | undefined): Record<string, string> {
  const labels: Record<string, string> = {}
  if (!raw) return labels
  for (const match of raw.matchAll(LABEL_RE)) {
    const key = match[1]
    const value = match[2]
    if (key !== undefined && value !== undefined) {
      labels[key] = value.replace(/\\"/g, '"').replace(/\\\\/g, '\\')
    }
  }
  return labels
}

function parseValue(raw: string): number | null {
  if (raw === 'NaN') return Number.NaN
  if (raw === '+Inf') return Number.POSITIVE_INFINITY
  if (raw === '-Inf') return Number.NEGATIVE_INFINITY
  const value = Number(raw)
  return Number.isFinite(value) || Number.isNaN(value) ? value : null
}

function familyForSample(families: Map<string, MetricFamily>, sampleName: string): MetricFamily {
  const exact = families.get(sampleName)
  if (exact) return exact

  let stripped = sampleName
  for (const suffix of SAMPLE_SUFFIXES) {
    if (stripped.endsWith(suffix)) {
      stripped = stripped.slice(0, -suffix.length)
      break
    }
  }
  const merged = families.get(stripped)
  if (merged) return merged

  const family: MetricFamily = { name: stripped, help: '', type: 'untyped', samples: [] }
  families.set(stripped, family)
  return family
}

/** Parse Prometheus exposition text. Unknown lines are skipped silently. */
export function parsePrometheus(text: string): MetricFamily[] {
  const families = new Map<string, MetricFamily>()

  const registerFamily = (name: string): MetricFamily => {
    const existing = families.get(name)
    if (existing) return existing
    const family: MetricFamily = { name, help: '', type: 'untyped', samples: [] }
    families.set(name, family)
    return family
  }

  for (const rawLine of text.split(/\r?\n/)) {
    const line = rawLine.trim()
    if (!line) continue

    if (line.startsWith('# HELP ')) {
      const rest = line.slice(7)
      const space = rest.indexOf(' ')
      if (space > 0) {
        registerFamily(rest.slice(0, space)).help = rest.slice(space + 1)
      }
      continue
    }
    if (line.startsWith('# TYPE ')) {
      const rest = line.slice(7)
      const space = rest.indexOf(' ')
      if (space > 0) {
        registerFamily(rest.slice(0, space)).type = rest.slice(space + 1)
      }
      continue
    }
    if (line.startsWith('#')) continue

    const match = SAMPLE_RE.exec(line)
    if (!match) continue
    const sampleName = match[1]
    const rawValue = match[3]
    if (!sampleName || rawValue === undefined) continue
    const value = parseValue(rawValue)
    if (value === null) continue
    familyForSample(families, sampleName).samples.push({
      name: sampleName,
      labels: parseLabels(match[2]),
      value,
    })
  }

  return [...families.values()]
}

function sampleSum(familyName: string, families: MetricFamily[]): number {
  const family = families.find((item) => item.name === familyName)
  if (!family) return 0
  return family.samples
    .filter((sample) => sample.name === familyName || sample.name === `${familyName}_total`)
    .reduce((acc, sample) => acc + (Number.isFinite(sample.value) ? sample.value : 0), 0)
}

function quantile(buckets: LatencyBucket[], totalCount: number, q: number): number | null {
  if (totalCount <= 0 || buckets.length === 0) return null
  const target = q * totalCount
  for (const bucket of buckets) {
    if (bucket.le !== '+Inf' && bucket.count >= target) {
      return bucket.le
    }
  }
  const finite = buckets.filter((bucket): bucket is LatencyBucket & { le: number } => bucket.le !== '+Inf')
  return finite.length > 0 ? finite[finite.length - 1]!.le : null
}

/** Request / error / cache / provider call / latency summaries. */
export function summarizeMetrics(families: MetricFamily[]): MetricsSummary {
  const requests = sampleSum('mcp_prism_search_requests_total', families)
  const errors = sampleSum('mcp_prism_search_errors_total', families)
  const cacheHits = sampleSum('mcp_prism_cache_hits_total', families)

  const callsFamily = families.find((item) => item.name === 'mcp_prism_provider_calls_total')
  const providerCalls: ProviderCallStat[] = (callsFamily?.samples ?? []).map((sample) => ({
    provider: sample.labels.provider ?? '(unknown)',
    outcome: sample.labels.outcome ?? '(unknown)',
    count: sample.value,
  }))
  providerCalls.sort((a, b) => b.count - a.count)

  const latencyFamily = families.find((item) => item.name === 'mcp_prism_search_latency_seconds')
  const bucketSamples = (latencyFamily?.samples ?? []).filter(
    (sample) => sample.name === 'mcp_prism_search_latency_seconds_bucket',
  )
  const buckets: LatencyBucket[] = bucketSamples
    .map((sample) => {
      const rawLe = sample.labels.le
      return {
        le: (rawLe === '+Inf' ? '+Inf' : Number(rawLe)) as number | '+Inf',
        count: sample.value,
      }
    })
    .sort((a, b) => {
      if (a.le === '+Inf') return 1
      if (b.le === '+Inf') return -1
      return (a.le as number) - (b.le as number)
    })
  const sum = (latencyFamily?.samples ?? [])
    .filter((sample) => sample.name === 'mcp_prism_search_latency_seconds_sum')
    .reduce((acc, sample) => acc + (Number.isFinite(sample.value) ? sample.value : 0), 0)
  const count = (latencyFamily?.samples ?? [])
    .filter((sample) => sample.name === 'mcp_prism_search_latency_seconds_count')
    .reduce((acc, sample) => acc + (Number.isFinite(sample.value) ? sample.value : 0), 0)

  return {
    requests,
    errors,
    cacheHits,
    errorRate: requests > 0 ? errors / requests : 0,
    cacheHitRate: requests > 0 ? cacheHits / requests : null,
    providerCalls,
    latency: {
      buckets,
      sum,
      count,
      p50: quantile(buckets, count, 0.5),
      p95: quantile(buckets, count, 0.95),
      p99: quantile(buckets, count, 0.99),
    },
  }
}

export function parseMetricsText(text: string): MetricsSummary {
  return summarizeMetrics(parsePrometheus(text))
}
