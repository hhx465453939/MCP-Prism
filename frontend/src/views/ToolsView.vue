<script setup lang="ts">
import { computed, h, ref } from 'vue'
import { NTag } from 'naive-ui'
import type { DataTableColumns, SelectOption } from 'naive-ui'
import { useAdminStore } from '../stores/admin'
import { tokens } from '../theme'
import type { ToolDefinition } from '../lib/types'

const store = useAdminStore()

const keyword = ref('')
const originFilter = ref<string>('all')

const originOptions: SelectOption[] = [
  { label: '全部来源', value: 'all' },
  { label: '内置', value: 'builtin' },
  { label: 'stdio 透传', value: 'stdio' },
]

const builtinCount = computed(() => store.tools.filter((tool) => tool.origin === 'builtin').length)
const stdioCount = computed(() => store.tools.filter((tool) => tool.origin === 'stdio').length)

const filtered = computed(() => {
  const query = keyword.value.trim().toLowerCase()
  return store.tools.filter((tool) => {
    if (originFilter.value !== 'all' && tool.origin !== originFilter.value) return false
    if (!query) return true
    return [tool.name, tool.description].join(' ').toLowerCase().includes(query)
  })
})

const columns: DataTableColumns<ToolDefinition> = [
  {
    title: '工具名',
    key: 'name',
    width: 280,
    render: (row) => h('span', { class: 'mono', style: { fontWeight: '600' } }, row.name),
  },
  {
    title: '来源',
    key: 'origin',
    width: 130,
    render: (row) =>
      h(
        NTag,
        {
          size: 'small',
          bordered: false,
          type: row.origin === 'builtin' ? 'info' : 'success',
          style: row.origin === 'builtin' ? { background: tokens.accentSoft } : {},
        },
        { default: () => (row.origin === 'builtin' ? '内置' : 'stdio 透传') },
      ),
  },
  { title: '描述', key: 'description', ellipsis: { tooltip: true } },
  {
    title: '入参 Schema',
    key: 'inputSchema',
    width: 90,
    render: () => h('span', { style: { color: tokens.textMuted } }, '展开查看'),
  },
  {
    type: 'expand',
    renderExpand: (row) =>
      h(
        'pre',
        { class: 'json-view', style: { margin: '8px 0' } },
        JSON.stringify(row.inputSchema, null, 2),
      ),
  },
]
</script>

<template>
  <n-card size="small">
    <div class="card-title-row">
      <span style="font-weight: 600">
        MCP 工具全览 · 共 {{ store.tools.length }} 个（内置 {{ builtinCount }} · stdio 透传 {{ stdioCount }}）
      </span>
      <div style="display: flex; gap: 8px">
        <n-select
          v-model:value="originFilter"
          :options="originOptions"
          size="small"
          style="width: 140px"
        />
        <n-input
          v-model:value="keyword"
          placeholder="搜索工具名 / 描述"
          size="small"
          style="width: 220px"
          clearable
        />
      </div>
    </div>
    <n-data-table
      :columns="columns"
      :data="filtered"
      :row-key="(row: ToolDefinition) => row.name"
      size="small"
      :bordered="false"
      :single-line="false"
    />
  </n-card>
</template>
