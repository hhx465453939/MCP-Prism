<script setup lang="ts">
import { h, ref } from 'vue'
import { NTag } from 'naive-ui'
import type { DataTableColumns } from 'naive-ui'
import { useAdminStore } from '../stores/admin'
import { categoryColor, tokens } from '../theme'
import type { ToolDefinition } from '../lib/types'

const store = useAdminStore()

// 每个 provider 一张卡：状态徽标 + 工具数；展开时按需拉取透传工具清单
const expandedTools = ref<Record<string, ToolDefinition[]>>({})
const expandedLoading = ref<Record<string, boolean>>({})
const expandedError = ref<Record<string, string>>({})
const activeKey = ref<string[]>([])

async function loadTools(providerId: string) {
  if (expandedTools.value[providerId]) return
  expandedLoading.value[providerId] = true
  expandedError.value[providerId] = ''
  try {
    expandedTools.value[providerId] = await store.listStdioTools(providerId)
  } catch (error) {
    expandedError.value[providerId] = error instanceof Error ? error.message : String(error)
  } finally {
    expandedLoading.value[providerId] = false
  }
}

function onExpanded(names: string | number | Array<string | number>) {
  const list = Array.isArray(names) ? names.map(String) : [String(names)]
  activeKey.value = list
  list.forEach(loadTools)
}

function toolColumns(): DataTableColumns<ToolDefinition> {
  return [
    {
      title: '工具名',
      key: 'name',
      width: 260,
      render: (row) => h('span', { class: 'mono' }, row.name),
    },
    { title: '描述', key: 'description' },
    {
      title: '入参 Schema',
      key: 'inputSchema',
      width: 380,
      render: (row) =>
        h(
          'pre',
          { class: 'json-view', style: { margin: 0, maxHeight: '220px' } },
          JSON.stringify(row.inputSchema, null, 2),
        ),
    },
  ]
}
</script>

<template>
  <div>
    <n-empty
      v-if="store.stdio.length === 0"
      description="当前没有 stdio 型 MCP provider（检查 config/prism/stdio_providers.json）"
      style="margin-top: 60px"
    />
    <n-collapse
      v-else
      v-model:value="activeKey"
      accordion
      @update:value="onExpanded"
    >
      <n-collapse-item
        v-for="provider in store.stdio"
        :key="provider.id"
        :name="provider.id"
      >
        <template #header>
          <span style="display: inline-flex; align-items: center; gap: 8px">
            <span
              :style="{
                width: '8px',
                height: '8px',
                borderRadius: '50%',
                background: provider.online ? tokens.success : tokens.danger,
                display: 'inline-block',
              }"
            />
            <span style="font-weight: 600">{{ provider.title }}</span>
            <span
              class="mono"
              style="color: var(--text-muted)"
            >{{ provider.id }}</span>
          </span>
        </template>
        <template #header-extra>
          <span style="display: inline-flex; gap: 6px; align-items: center">
            <n-tag
              size="small"
              :bordered="false"
              :color="{ color: 'transparent', textColor: categoryColor(provider.category) }"
            >
              {{ provider.category }}
            </n-tag>
            <n-tag
              size="small"
              :type="provider.online ? 'success' : 'error'"
              :bordered="false"
            >
              {{ provider.online ? '在线' : '离线' }}
            </n-tag>
            <n-tag
              size="small"
              :bordered="false"
            >{{ provider.tool_count }} 工具</n-tag>
          </span>
        </template>

        <div style="color: var(--text-muted); font-size: 12px; margin-bottom: 10px">
          command: <span class="mono">{{ provider.command }}</span>
          <span v-if="!provider.enabled"> · 已禁用</span>
        </div>

        <n-spin :show="expandedLoading[provider.id] ?? false">
          <n-alert
            v-if="expandedError[provider.id]"
            type="error"
            :bordered="false"
            style="margin-bottom: 8px"
          >
            工具清单加载失败：{{ expandedError[provider.id] }}
          </n-alert>
          <n-empty
            v-else-if="(expandedTools[provider.id] ?? []).length === 0 && !(expandedLoading[provider.id] ?? false)"
            description="该 provider 没有透传工具"
            size="small"
          />
          <n-data-table
            v-else
            :columns="toolColumns()"
            :data="expandedTools[provider.id] ?? []"
            :row-key="(row: ToolDefinition) => row.name"
            size="small"
            :bordered="false"
            :single-line="false"
          />
        </n-spin>
      </n-collapse-item>
    </n-collapse>
  </div>
</template>
