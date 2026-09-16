// Prometheus 文本格式解析（ADR-04：前端解析，零后端复杂度）
// 输入：GET /api/v1/admin/metrics 原样文本；输出：按 metric family 分组的样本
// 设计为容错解析：无法识别的行静默跳过；解析失败时调用方可回落「原始文本查看」

export interface MetricSample {
  name: string
  labels: Record<string, string>
  value: number
}

export interface MetricFamily {
  name: string
  help: string
  type: string // counter | gauge | histogram | summary | untyped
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

const SAMPLE_RE =
  /^([a-zA-Z_:][a-zA-Z0-9_:]*)(\{[^}]*\})?\s+([^\s]+)(\s+[^\s]+)?$/
const LABEL_RE = /([a-zA-Z_][a-zA-Z0-9_]*)="((?:[^"\\]|\\.)*)"/g

// 样本名的后缀：直方图子样本（_bucket/_sum/_count）+ prometheus-client 给 counter 追加的 _total
const SAMPLE_SUFFIXES = ['_bucket', '_sum', '_count', '_total']

function parseLabels(raw: string | undefined): Record<string, string> {
  const labels: Record<string, string> = {}
  if (!raw) return labels
  for (const match of raw.matchAll(LABEL_RE)) {
    labels[match[1]] = match[2].replace(/\\"/g, '"').replace(/\\\\/g, '\\')
  }
  return labels
}

function parseValue(raw: string): number | null {
  if (raw === 'NaN') return NaN
  if (raw === '+Inf') return Infinity
  if (raw === '-Inf') return -Infinity
  const value = Number(raw)
  return Number.isFinite(value) || Number.isNaN(value) ? value : null
}

/**
 * 样本行归并到 metric family：
 * 1) 样本名与 family 名完全一致 → 直接命中；
 * 2) 否则剥一个样本后缀（_bucket/_sum/_count/_total）后按剩余名命中
 *    （counter 样本 `x_total_total` → `x_total`；直方图 `x_bucket` → `x`）；
 * 3) 都未命中 → 以剥后缀后的名字新建 family（TYPE 行先到时通常走 1/2 命中）。
 */
function familyForSample(
  families: Map<string, MetricFamily>,
  sampleName: string,
): MetricFamily {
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

/** 解析 Prometheus 文本为 metric family 列表（未知行跳过，不抛错）。 */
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
    const value = parseValue(match[3])
    if (value === null) continue
    familyForSample(families, match[1]).samples.push({
      name: match[1],
      labels: parseLabels(match[2]),
      value,
    })
  }

  return [...families.values()]
}

function sampleSum(familyName: string, families: MetricFamily[]): number {
  const family = families.find((item) => item.name === familyName)
  if (!family) return 0
  // counter 样本可能为 `family_total`（prometheus-client 追加 _total 的产物）
  return family.samples
    .filter((sample) => sample.name === familyName || sample.name === `${familyName}_total`)
    .reduce((acc, sample) => acc + sample.value, 0)
}

/** 累计直方图分位估算：le 覆盖目标累计值的最小 bucket 上界。 */
function quantile(
  buckets: LatencyBucket[],
  totalCount: number,
  q: number,
): number | null {
  if (totalCount <= 0 || buckets.length === 0) return null
  const target = q * totalCount
  for (const bucket of buckets) {
    if (bucket.le !== '+Inf' && bucket.count >= target) {
      return bucket.le
    }
  }
  const finite = buckets.filter((bucket) => bucket.le !== '+Inf')
  return finite.length > 0 ? (finite[finite.length - 1].le as number) : null
}

/** 请求/错误/缓存/Provider 调用/延迟分位的汇总（与 curl /metrics 数值同口径）。 */
export function summarizeMetrics(families: MetricFamily[]): MetricsSummary {
  const requests = sampleSum('mcp_prism_search_requests_total', families)
  const errors = sampleSum('mcp_prism_search_errors_total', families)
  const cacheHits = sampleSum('mcp_prism_cache_hits_total', families)

  const callsFamily = families.find(
    (item) => item.name === 'mcp_prism_provider_calls_total',
  )
  const providerCalls: ProviderCallStat[] = (callsFamily?.samples ?? []).map((sample) => ({
    provider: sample.labels.provider ?? '(unknown)',
    outcome: sample.labels.outcome ?? '(unknown)',
    count: sample.value,
  }))
  providerCalls.sort((a, b) => b.count - a.count)

  const latencyFamily = families.find(
    (item) => item.name === 'mcp_prism_search_latency_seconds',
  )
  const bucketSamples = (latencyFamily?.samples ?? []).filter(
    (sample) => sample.name === 'mcp_prism_search_latency_seconds_bucket',
  )
  const buckets: LatencyBucket[] = bucketSamples
    .map((sample) => ({
      le: (sample.labels.le === '+Inf' ? '+Inf' : Number(sample.labels.le)) as number | '+Inf',
      count: sample.value,
    }))
    .sort((a, b) => {
      if (a.le === '+Inf') return 1
      if (b.le === '+Inf') return -1
      return (a.le as number) - (b.le as number)
    })
  const sum = (latencyFamily?.samples ?? [])
    .filter((sample) => sample.name === 'mcp_prism_search_latency_seconds_sum')
    .reduce((acc, sample) => acc + sample.value, 0)
  const count = (latencyFamily?.samples ?? [])
    .filter((sample) => sample.name === 'mcp_prism_search_latency_seconds_count')
    .reduce((acc, sample) => acc + sample.value, 0)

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
