<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { useMessage } from 'naive-ui'
import { useAdminStore } from '../stores/admin'
import type { UnifiedSearchRequest } from '../lib/types'

const store = useAdminStore()
const message = useMessage()

const prewarmRaw = ref(
  JSON.stringify(
    [
      {
        query: 'rust axum tutorial',
        search_type: 'web',
        options: { limit: 5 },
      },
    ],
    null,
    2,
  ),
)
const invalidateRaw = ref(
  JSON.stringify(
    {
      query: 'rust axum tutorial',
      search_type: 'web',
      options: { limit: 5 },
    },
    null,
    2,
  ),
)
const prewarmResults = ref<{ status: string; key?: string; error?: string }[]>([])
const invalidatedKey = ref('')
const busy = ref(false)

onMounted(() => {
  store.loadCache()
})

function parseJson(raw: string): unknown {
  return JSON.parse(raw)
}

async function prewarm() {
  let parsed: unknown
  try {
    parsed = parseJson(prewarmRaw.value)
  } catch {
    message.error('预热请求体不是合法 JSON')
    return
  }
  const requests = Array.isArray(parsed) ? parsed : [parsed]
  for (const request of requests) {
    if (!isSearchRequest(request)) {
      message.error('请求体需符合 UnifiedSearchRequest（至少包含 query 字段）')
      return
    }
  }
  busy.value = true
  prewarmResults.value = []
  try {
    const { results } = await store.prewarm(requests as UnifiedSearchRequest[])
    prewarmResults.value = results
    const okCount = results.filter((item) => item.status === 'ok').length
    message.success(`预热完成：${okCount}/${results.length} 条成功`)
  } catch (error) {
    message.error(`预热失败：${error instanceof Error ? error.message : String(error)}`)
  } finally {
    busy.value = false
  }
}

async function invalidate() {
  let request: unknown
  try {
    request = parseJson(invalidateRaw.value)
  } catch {
    message.error('失效请求体不是合法 JSON')
    return
  }
  if (!isSearchRequest(request)) {
    message.error('请求体需符合 UnifiedSearchRequest（至少包含 query 字段）')
    return
  }
  busy.value = true
  invalidatedKey.value = ''
  try {
    const { invalidated_key } = await store.invalidate(request as UnifiedSearchRequest)
    invalidatedKey.value = invalidated_key
    message.success('缓存已失效')
  } catch (error) {
    message.error(`失效失败：${error instanceof Error ? error.message : String(error)}`)
  } finally {
    busy.value = false
  }
}

function isSearchRequest(value: unknown): boolean {
  return typeof value === 'object' && value !== null && 'query' in value
}
</script>

<template>
  <div>
    <n-card
      size="small"
      class="page-block"
    >
      <div class="card-title-row">
        <span style="font-weight: 600">缓存层状态</span>
      </div>
      <n-descriptions
        bordered
        :column="3"
        size="small"
        label-placement="left"
      >
        <n-descriptions-item label="内存缓存">
          {{ store.cache?.memory_cache_enabled ? '已启用' : '关闭' }}
        </n-descriptions-item>
        <n-descriptions-item label="Redis">
          {{ store.cache?.redis_enabled ? '已启用' : '未配置' }}
        </n-descriptions-item>
        <n-descriptions-item label="Redis URL">
          {{ store.cache?.redis_url_shadowed ? '已配置（已脱敏，不回显）' : '未配置' }}
        </n-descriptions-item>
      </n-descriptions>
    </n-card>

    <n-grid
      :x-gap="14"
      :cols="2"
      item-responsive="true"
      responsive="screen"
    >
      <n-gi span="2 m:1">
        <n-card
          title="按请求体预热"
          size="small"
          class="page-block"
        >
          <div style="color: var(--text-muted); font-size: 12px; margin-bottom: 8px">
            UnifiedSearchRequest JSON（对象或数组）；与 unified_search 请求体同构。
          </div>
          <n-input
            v-model:value="prewarmRaw"
            type="textarea"
            :autosize="{ minRows: 7, maxRows: 14 }"
            class="mono"
          />
          <n-button
            type="primary"
            style="margin-top: 10px"
            :loading="busy"
            @click="prewarm"
          >
            预热
          </n-button>

          <template v-if="prewarmResults.length > 0">
            <div
              class="card-title-row"
              style="margin-top: 14px"
            >
              <span style="font-size: 13px; font-weight: 600">结果（{{ prewarmResults.length }}）</span>
            </div>
            <n-list
              bordered
              size="small"
            >
              <n-list-item
                v-for="(item, index) in prewarmResults"
                :key="index"
              >
                <span
                  v-if="item.status === 'ok'"
                  class="mono"
                  style="color: var(--text-secondary)"
                >
                  {{ item.key }}
                </span>
                <span
                  v-else
                  class="mono"
                  style="color: var(--text-muted)"
                >{{ item.error }}</span>
              </n-list-item>
            </n-list>
          </template>
        </n-card>
      </n-gi>

      <n-gi span="2 m:1">
        <n-card
          title="按请求体失效单条"
          size="small"
          class="page-block"
        >
          <div style="color: var(--text-muted); font-size: 12px; margin-bottom: 8px">
            请求体需与写入时完全一致（含 options），否则缓存 key 对不上。
          </div>
          <n-input
            v-model:value="invalidateRaw"
            type="textarea"
            :autosize="{ minRows: 7, maxRows: 14 }"
            class="mono"
          />
          <n-button
            type="error"
            style="margin-top: 10px"
            :loading="busy"
            @click="invalidate"
          >
            失效
          </n-button>

          <template v-if="invalidatedKey">
            <div
              class="card-title-row"
              style="margin-top: 14px"
            >
              <span style="font-size: 13px; font-weight: 600">已失效 key</span>
            </div>
            <span
              class="mono"
              style="color: var(--text-secondary)"
            >{{ invalidatedKey }}</span>
          </template>
        </n-card>
      </n-gi>
    </n-grid>
  </div>
</template>
