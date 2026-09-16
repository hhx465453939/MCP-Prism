<script setup lang="ts">
import { computed, h, ref } from 'vue'
import { NTag, NTooltip } from 'naive-ui'
import type { DataTableColumns } from 'naive-ui'
import { useAdminStore } from '../stores/admin'
import { categoryColor, tokens } from '../theme'
import type { ProviderEntry } from '../lib/types'

const store = useAdminStore()

// 不可用原因推断（CHANGE §2 目标 2：不可用的给出缺什么）
function unavailableReason(provider: ProviderEntry): string {
  if (!provider.available && provider.requires_api_key) return '缺少 API Key'
  if (!provider.available && !provider.base_url) return '缺少 BaseUrl'
  if (!provider.available) return '被禁用或配置不完整'
  return ''
}

const keyword = ref('')

const filtered = computed(() => {
  const query = keyword.value.trim().toLowerCase()
  if (!query) return store.providers
  return store.providers.filter((provider) =>
    [provider.id, provider.title, provider.category, provider.notes ?? '']
      .join(' ')
      .toLowerCase()
      .includes(query),
  )
})

const columns = computed<DataTableColumns<ProviderEntry>>(() => [
  {
    title: 'Provider',
    key: 'title',
    width: 210,
    render: (row) =>
      h('div', {}, [
        h('div', { style: { fontWeight: '600' } }, row.title),
        h('div', { class: 'mono', style: { color: tokens.textMuted } }, row.id),
      ]),
  },
  {
    title: '分类',
    key: 'category',
    width: 110,
    render: (row) =>
      h(
        NTag,
        {
          size: 'small',
          bordered: false,
          color: { color: 'transparent', textColor: categoryColor(row.category) },
        },
        { default: () => row.category },
      ),
  },
  {
    title: '可用性',
    key: 'available',
    width: 150,
    render: (row) => {
      const reason = unavailableReason(row)
      if (row.available) {
        return h(NTag, { size: 'small', type: 'success', bordered: false }, { default: () => '可用' })
      }
      const tag = h(
        NTag,
        { size: 'small', type: 'error', bordered: false },
        { default: () => `不可用 · ${reason}` },
      )
      return h(NTooltip, {}, { trigger: () => tag, default: () => row.notes ?? reason })
    },
  },
  {
    title: '能力域',
    key: 'capabilities',
    render: (row) =>
      h(
        'div',
        { style: { display: 'flex', gap: '4px', flexWrap: 'wrap' } },
        row.capabilities.map((capability) =>
          h(
            NTag,
            { size: 'tiny', bordered: false, round: true, key: capability },
            { default: () => capability },
          ),
        ),
      ),
  },
  {
    title: '鉴权',
    key: 'requires_api_key',
    width: 130,
    render: (row) => {
      if (row.available && !row.requires_api_key) {
        return h(
          NTag,
          { size: 'tiny', bordered: false, color: { color: 'transparent', textColor: tokens.textMuted } },
          { default: () => '无 Key 公共源' },
        )
      }
      return h(
        NTag,
        { size: 'tiny', bordered: false, type: row.requires_api_key ? 'info' : 'default' },
        { default: () => (row.requires_api_key ? '需要 API Key' : '无需 Key') },
      )
    },
  },
  {
    title: 'BaseUrl',
    key: 'base_url',
    width: 250,
    render: (row) =>
      h(
        'span',
        { class: 'mono', style: { color: row.base_url ? tokens.textSecondary : tokens.textMuted } },
        row.base_url ?? '(未配置)',
      ),
  },
])
</script>

<template>
  <n-card size="small">
    <div class="card-title-row">
      <span style="font-weight: 600">Provider 目录（{{ filtered.length }}/{{ store.providers.length }}）</span>
      <n-input
        v-model:value="keyword"
        placeholder="搜索 id / 标题 / 分类"
        size="small"
        style="max-width: 240px"
        clearable
      />
    </div>
    <n-data-table
      :columns="columns"
      :data="filtered"
      :row-key="(row: ProviderEntry) => row.id"
      size="small"
      :bordered="false"
      :single-line="false"
    />
  </n-card>
</template>
