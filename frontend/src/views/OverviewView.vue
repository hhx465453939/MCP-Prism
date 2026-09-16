<script setup lang="ts">
import { computed } from 'vue'
import { useAdminStore } from '../stores/admin'
import SimpleChart from '../components/SimpleChart.vue'
import { tokens } from '../theme'

const store = useAdminStore()

const overview = computed(() => store.overview)

const statCards = computed(() => {
  const o = overview.value
  if (!o) return []
  return [
    {
      label: 'Provider 可用',
      value: `${o.providers_available}/${o.providers_total}`,
      tone: o.providers_available > 0 ? 'success' : 'warning',
      hint: '当前可用 / 目录总数（含 stdio）',
    },
    {
      label: 'stdio 在线',
      value: `${o.stdio_online}/${o.stdio_total}`,
      tone: o.stdio_total === 0 ? 'muted' : o.stdio_online === o.stdio_total ? 'success' : 'danger',
      hint: '透传型 MCP 子进程存活 / 配置数',
    },
    {
      label: '累计请求',
      value: formatNumber(store.metricsSummary?.requests ?? 0),
      tone: 'accent',
      hint: 'unified_search 全部请求（进程生命周期）',
    },
    {
      label: '错误率',
      value: percent(store.metricsSummary?.errorRate ?? 0),
      tone: (store.metricsSummary?.errorRate ?? 0) > 0.1 ? 'danger' : 'success',
      hint: `失败 ${formatNumber(store.metricsSummary?.errors ?? 0)} 次`,
    },
    {
      label: '缓存命中',
      value: formatNumber(store.metricsSummary?.cacheHits ?? 0),
      tone: 'accent',
      hint: store.metricsSummary?.cacheHitRate != null ? `命中率 ${percent(store.metricsSummary.cacheHitRate)}` : '暂无命中率（请求为 0）',
    },
    {
      label: 'SSE 会话',
      value: String(o.sse_sessions),
      tone: 'muted',
      hint: '活跃 MCP SSE 会话数',
    },
  ]
})

const runtimeRows = computed(() => {
  const o = overview.value
  if (!o) return []
  return [
    { label: '服务版本', value: `v${o.version}` },
    { label: '监听地址', value: `${o.host}:${o.port}` },
    { label: '面板端口', value: String(o.admin_port) },
    { label: '路由模式', value: o.routing_mode },
    { label: '代理模式', value: o.proxy_mode },
    { label: 'Redis 缓存', value: o.redis_enabled ? '已启用' : '未配置' },
    { label: '内存缓存', value: o.memory_cache_enabled ? '已启用' : '关闭' },
    { label: '客户端 Key 校验', value: o.require_client_key ? '开启（Bearer）' : '关闭（内网直读）' },
  ]
})

const trendOption = computed(() => {
  const history = store.history
  return {
    backgroundColor: 'transparent',
    grid: { left: 46, right: 18, top: 28, bottom: 30 },
    tooltip: { trigger: 'axis' },
    legend: { data: ['累计请求', '增量'], textStyle: { color: tokens.textSecondary }, top: 0 },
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
        areaStyle: { color: 'rgba(77,163,255,0.12)' },
      },
      {
        name: '增量',
        type: 'bar',
        data: history.map((point) => point.delta),
        itemStyle: { color: 'rgba(53,194,138,0.65)', borderRadius: [2, 2, 0, 0] },
      },
    ],
  }
})

const cardColor: Record<string, string> = {
  success: tokens.success,
  warning: tokens.warning,
  danger: tokens.danger,
  accent: tokens.accent,
  muted: tokens.textMuted,
}

function formatNumber(value: number): string {
  if (Number.isNaN(value)) return '-'
  return new Intl.NumberFormat('zh-CN').format(value)
}

function percent(value: number): string {
  return `${(value * 100).toFixed(1)}%`
}
</script>

<template>
  <div>
    <n-grid
      :x-gap="14"
      :y-gap="14"
      :cols="3"
      item-responsive="true"
      responsive="screen"
    >
      <n-gi
        v-for="card in statCards"
        :key="card.label"
        span="3 s:1 m:1"
      >
        <n-card size="small">
          <div class="card-title-row">
            <span style="color: var(--text-muted); font-size: 12px">{{ card.label }}</span>
            <n-tag
              size="tiny"
              :bordered="false"
              round
            >
              {{ card.hint }}
            </n-tag>
          </div>
          <div
            style="font-size: 30px; font-weight: 600; line-height: 1.1"
            :style="{ color: cardColor[card.tone] ?? tokens.textPrimary }"
          >
            {{ card.value }}
          </div>
        </n-card>
      </n-gi>
    </n-grid>

    <n-grid
      :x-gap="14"
      :cols="2"
      item-responsive="true"
      responsive="screen"
      style="margin-top: 14px"
    >
      <n-gi span="2 m:1">
        <n-card
          title="运行态（reload 后即时刷新）"
          size="small"
          class="page-block"
        >
          <n-descriptions
            bordered
            :column="1"
            size="small"
            label-placement="left"
          >
            <n-descriptions-item
              v-for="row in runtimeRows"
              :key="row.label"
              :label="row.label"
            >
              {{ row.value }}
            </n-descriptions-item>
          </n-descriptions>
        </n-card>
      </n-gi>
      <n-gi span="2 m:1">
        <n-card
          title="请求趋势（面板侧 5s 采样）"
          size="small"
          class="page-block"
        >
          <SimpleChart
            :option="trendOption"
            :height="340"
          />
        </n-card>
      </n-gi>
    </n-grid>
  </div>
</template>
