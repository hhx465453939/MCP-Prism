<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useMessage } from 'naive-ui'
import { useAdminStore } from '../stores/admin'
import SimpleChart from '../components/SimpleChart.vue'
import { tokens } from '../theme'

const store = useAdminStore()
const message = useMessage()
const showRaw = ref(false)

const summary = computed(() => store.metricsSummary)

const kpis = computed(() => {
  const s = summary.value
  if (!s) return []
  return [
    { label: '累计请求', value: formatNumber(s.requests), hint: 'mcp_prism_search_requests_total' },
    {
      label: '累计错误',
      value: formatNumber(s.errors),
      hint: `mcp_prism_search_errors_total · 错误率 ${(s.errorRate * 100).toFixed(1)}%`,
    },
    {
      label: '缓存命中',
      value: formatNumber(s.cacheHits),
      hint: `mcp_prism_cache_hits_total${s.cacheHitRate != null ? ` · 命中率 ${(s.cacheHitRate * 100).toFixed(1)}%` : ''}`,
    },
    {
      label: '平均延迟',
      value: s.latency.count > 0 ? `${((s.latency.sum / s.latency.count) * 1000).toFixed(0)} ms` : '-',
      hint: `p50 ${ms(s.latency.p50)} · p95 ${ms(s.latency.p95)} · p99 ${ms(s.latency.p99)}`,
    },
  ]
})

// Provider 调用 TOP（横向条形，成功/失败着色）
const providerOption = computed(() => {
  const calls = (summary.value?.providerCalls ?? []).slice(0, 12)
  const providers = [...new Set(calls.map((call) => call.provider))].reverse()
  const success = providers.map((provider) =>
    calls
      .filter((call) => call.provider === provider && call.outcome === 'success')
      .reduce((acc, call) => acc + call.count, 0),
  )
  const failure = providers.map((provider) =>
    calls
      .filter((call) => call.provider === provider && call.outcome !== 'success')
      .reduce((acc, call) => acc + call.count, 0),
  )
  return {
    backgroundColor: 'transparent',
    grid: { left: 130, right: 24, top: 20, bottom: 30 },
    tooltip: { trigger: 'axis', axisPointer: { type: 'shadow' } },
    legend: { data: ['success', 'failure'], textStyle: { color: tokens.textSecondary }, top: 0 },
    xAxis: {
      type: 'value',
      splitLine: { lineStyle: { color: tokens.borderSoft } },
      axisLabel: { color: tokens.textMuted },
    },
    yAxis: {
      type: 'category',
      data: providers,
      axisLine: { lineStyle: { color: tokens.borderSoft } },
      axisLabel: { color: tokens.textSecondary },
    },
    series: [
      {
        name: 'success',
        type: 'bar',
        stack: 'calls',
        data: success,
        itemStyle: { color: tokens.success },
        barMaxWidth: 16,
      },
      {
        name: 'failure',
        type: 'bar',
        stack: 'calls',
        data: failure,
        itemStyle: { color: tokens.danger, borderRadius: [0, 3, 3, 0] },
        barMaxWidth: 16,
      },
    ],
  }
})

// 延迟直方图（累计 bucket → 区间增量）
const latencyOption = computed(() => {
  const buckets = summary.value?.latency.buckets ?? []
  const finite = buckets.filter((bucket) => bucket.le !== '+Inf') as { le: number; count: number }[]
  const edges = finite.map((bucket) => (bucket.le * 1000).toFixed(0) + 'ms')
  const deltas = finite.map((bucket, index) =>
    bucket.count - (index > 0 ? finite[index - 1].count : 0),
  )
  return {
    backgroundColor: 'transparent',
    grid: { left: 60, right: 20, top: 20, bottom: 34 },
    tooltip: { trigger: 'axis' },
    xAxis: {
      type: 'category',
      data: edges,
      name: '区间上界',
      nameTextStyle: { color: tokens.textMuted },
      axisLine: { lineStyle: { color: tokens.borderSoft } },
      axisLabel: { color: tokens.textMuted, rotate: 30 },
    },
    yAxis: {
      type: 'value',
      splitLine: { lineStyle: { color: tokens.borderSoft } },
      axisLabel: { color: tokens.textMuted },
    },
    series: [
      {
        name: '请求数',
        type: 'bar',
        data: deltas,
        itemStyle: {
          color: {
            type: 'linear',
            x: 0, y: 0, x2: 0, y2: 1,
            colorStops: [
              { offset: 0, color: tokens.accent },
              { offset: 1, color: '#A45CC2' },
            ],
          },
          borderRadius: [3, 3, 0, 0],
        },
        barMaxWidth: 26,
      },
    ],
  }
})

const trendOption = computed(() => {
  const history = store.history
  return {
    backgroundColor: 'transparent',
    grid: { left: 46, right: 18, top: 28, bottom: 30 },
    tooltip: { trigger: 'axis' },
    legend: { data: ['累计请求', '每 5s 增量'], textStyle: { color: tokens.textSecondary }, top: 0 },
    xAxis: {
      type: 'category',
      data: history.map((point) => point.time),
      axisLine: { lineStyle: { color: tokens.borderSoft } },
      axisLabel: { color: tokens.textMuted },
    },
    yAxis: {
      type: 'value',
      splitLine: { lineStyle: { color: tokens.borderSoft } },
      axisLabel: { color: tokens.textMuted },
    },
    series: [
      {
        name: '累计请求',
        type: 'line',
        data: history.map((point) => point.requests),
        showSymbol: false,
        lineStyle: { color: tokens.accent, width: 2 },
        itemStyle: { color: tokens.accent },
      },
      {
        name: '每 5s 增量',
        type: 'bar',
        data: history.map((point) => point.delta),
        itemStyle: { color: 'rgba(165,92,194,0.6)', borderRadius: [2, 2, 0, 0] },
      },
    ],
  }
})

onMounted(() => {
  store.loadMetrics()
})

function formatNumber(value: number): string {
  if (Number.isNaN(value)) return '-'
  return new Intl.NumberFormat('zh-CN').format(value)
}

function ms(seconds: number | null): string {
  return seconds == null ? '-' : `${(seconds * 1000).toFixed(0)}ms`
}

async function copyRaw() {
  try {
    await navigator.clipboard?.writeText(store.metricsRaw)
    message.success('原始 metrics 文本已复制')
  } catch {
    message.warning('复制失败')
  }
}
</script>

<template>
  <div>
    <n-empty
      v-if="!summary"
      description="暂无指标数据（点右上「刷新」或等待自动轮询）"
      style="margin-top: 60px"
    />
    <template v-else>
      <n-grid
        :x-gap="14"
        :y-gap="14"
        :cols="4"
        item-responsive="true"
        responsive="screen"
        class="page-block"
      >
        <n-gi
          v-for="item in kpis"
          :key="item.label"
          span="4 s:2 m:1"
        >
          <n-card size="small">
            <div class="card-title-row">
              <span style="color: var(--text-muted); font-size: 12px">{{ item.label }}</span>
            </div>
            <div style="font-size: 26px; font-weight: 600; color: var(--accent)">
              {{ item.value }}
            </div>
            <div style="color: var(--text-muted); font-size: 11px; margin-top: 4px">
              {{ item.hint }}
            </div>
          </n-card>
        </n-gi>
      </n-grid>

      <n-grid
        :x-gap="14"
        :y-gap="14"
        :cols="2"
        item-responsive="true"
        responsive="screen"
      >
        <n-gi span="2 m:1">
          <n-card
            title="Provider 调用 TOP（成功/失败）"
            size="small"
            class="page-block"
          >
            <SimpleChart
              :option="providerOption"
              :height="360"
            />
          </n-card>
        </n-gi>
        <n-gi span="2 m:1">
          <n-card
            title="延迟直方图（bucket 区间增量）"
            size="small"
            class="page-block"
          >
            <SimpleChart
              :option="latencyOption"
              :height="360"
            />
          </n-card>
        </n-gi>
        <n-gi span="2">
          <n-card
            title="请求趋势（面板侧 5s 采样）"
            size="small"
            class="page-block"
          >
            <SimpleChart
              :option="trendOption"
              :height="260"
            />
          </n-card>
        </n-gi>
        <n-gi span="2">
          <n-card size="small">
            <div class="card-title-row">
              <span style="font-weight: 600">
                原始 Prometheus 文本（口径对码用 · 与 curl /metrics 一致）
              </span>
              <div style="display: flex; gap: 8px">
                <n-button
                  size="tiny"
                  @click="copyRaw"
                >
                  复制
                </n-button>
                <n-button
                  size="tiny"
                  @click="showRaw = !showRaw"
                >
                  {{ showRaw ? '收起' : '展开' }}
                </n-button>
              </div>
            </div>
            <pre
              v-if="showRaw"
              class="json-view"
            >{{ store.metricsRaw }}</pre>
          </n-card>
        </n-gi>
      </n-grid>
    </template>
  </div>
</template>
