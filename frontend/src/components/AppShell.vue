<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { useMessage } from 'naive-ui'
import { useAdminStore } from '../stores/admin'
import { getToken, setToken } from '../lib/api'
import { tokens } from '../theme'

const store = useAdminStore()
const route = useRoute()
const router = useRouter()
const message = useMessage()

// 「棱镜入口」顶栏：品牌 + 运行态（路由/代理/Redis/SSE 会话）
const menuOptions = [
  { label: '总览', key: 'overview' },
  { label: 'Provider', key: 'providers' },
  { label: 'stdio 工具', key: 'stdio' },
  { label: '工具全览', key: 'tools' },
  { label: 'Key 管理', key: 'keys' },
  { label: '缓存', key: 'cache' },
  { label: '配置', key: 'config' },
  { label: '指标', key: 'metrics' },
]

const activeKey = computed(() => (route.name as string) ?? 'overview')

const onMenuSelect = (key: string) => {
  router.push({ name: key })
}

let timer: ReturnType<typeof setInterval> | null = null
const startPolling = () => {
  stopPolling()
  timer = setInterval(() => {
    store.refreshAll()
  }, 5000)
}
const stopPolling = () => {
  if (timer) {
    clearInterval(timer)
    timer = null
  }
}

const onAutoRefreshChange = (enabled: boolean) => {
  if (enabled) startPolling()
  else stopPolling()
}

onMounted(() => {
  if (store.autoRefresh) startPolling()
  store.refreshAll()
})
onUnmounted(stopPolling)

const tokenInput = ref(getToken())
const saveToken = () => {
  setToken(tokenInput.value)
  message.success('访问令牌已保存')
  store.refreshAll()
}

const redisTagType = computed(() =>
  store.overview?.redis_enabled ? 'success' : 'default',
)
const keyGate = computed(() => store.overview?.require_client_key ?? false)
</script>

<template>
  <n-layout style="height: 100vh">
    <n-layout-header
      bordered
      style="height: 56px; display: flex; align-items: center; padding: 0 20px; gap: 16px"
    >
      <div style="display: flex; align-items: center; gap: 10px; min-width: 220px">
        <svg
          width="26"
          height="26"
          viewBox="0 0 32 32"
          aria-hidden="true"
        >
          <path
            d="M9 6 L23 6 L16 16 Z"
            :fill="tokens.accent"
          />
          <rect
            x="5"
            y="18"
            width="3"
            height="9"
            rx="1.5"
            fill="#35C28A"
          />
          <rect
            x="10"
            y="18"
            width="3"
            height="9"
            rx="1.5"
            fill="#46C0A8"
          />
          <rect
            x="15"
            y="18"
            width="3"
            height="9"
            rx="1.5"
            :fill="tokens.accent"
          />
          <rect
            x="20"
            y="18"
            width="3"
            height="9"
            rx="1.5"
            fill="#E3A63D"
          />
        </svg>
        <span style="font-weight: 600; font-size: 15px">MCP Prism · 管理台</span>
        <n-tag
          v-if="store.overview"
          size="tiny"
          :bordered="false"
          round
        >
          v{{ store.overview.version }}
        </n-tag>
      </div>

      <div style="flex: 1; display: flex; align-items: center; gap: 10px; justify-content: center; flex-wrap: wrap">
        <template v-if="store.overview">
          <n-tooltip>
            <template #trigger>
              <n-tag
                size="small"
                round
                :bordered="false"
              >
                {{ store.overview.routing_mode }}
              </n-tag>
            </template>
            路由模式
          </n-tooltip>
          <n-tooltip>
            <template #trigger>
              <n-tag
                size="small"
                round
                :bordered="false"
              >
                proxy: {{ store.overview.proxy_mode }}
              </n-tag>
            </template>
            代理模式
          </n-tooltip>
          <n-tooltip>
            <template #trigger>
              <n-tag
                size="small"
                round
                :type="redisTagType"
                :bordered="false"
              >
                {{ store.overview.redis_enabled ? 'Redis 已启用' : 'Redis 未配置' }}
              </n-tag>
            </template>
            缓存层状态
          </n-tooltip>
          <n-tooltip>
            <template #trigger>
              <n-tag
                size="small"
                round
                :bordered="false"
              >
                SSE 会话 {{ store.overview.sse_sessions }}
              </n-tag>
            </template>
            活跃 MCP SSE 会话数
          </n-tooltip>
          <n-tooltip>
            <template #trigger>
              <n-tag
                size="small"
                round
                :bordered="false"
                :type="store.overview.require_client_key ? 'warning' : 'default'"
              >
                {{ store.overview.require_client_key ? 'Key 校验开启' : 'Key 校验关闭' }}
              </n-tag>
            </template>
            require_client_key
          </n-tooltip>
        </template>
      </div>

      <div style="display: flex; align-items: center; gap: 10px">
        <span
          v-if="store.lastUpdated"
          class="mono"
          style="color: var(--text-muted); font-size: 11px"
        >
          {{ store.lastUpdated }}
        </span>
        <span style="display: inline-flex; align-items: center; gap: 4px; color: var(--text-muted); font-size: 12px">
          自动
          <n-switch
            size="small"
            :value="store.autoRefresh"
            @update:value="(v: boolean) => { store.autoRefresh = v; onAutoRefreshChange(v) }"
          />
        </span>
        <n-button
          size="small"
          :loading="store.loading"
          @click="store.refreshAll()"
        >
          刷新
        </n-button>
      </div>
    </n-layout-header>

    <n-layout
      has-sider
      style="height: calc(100vh - 56px)"
    >
      <n-layout-sider
        bordered
        :width="200"
        collapse-mode="width"
        :collapsed-width="56"
        show-trigger
      >
        <n-menu
          :options="menuOptions"
          :value="activeKey"
          @update:value="onMenuSelect"
        />
        <div
          v-if="keyGate"
          style="padding: 12px"
        >
          <div style="color: var(--text-muted); font-size: 11px; margin-bottom: 6px">
            已开启客户端 Key 校验
          </div>
          <n-input
            v-model:value="tokenInput"
            type="password"
            show-password-on="click"
            size="small"
            placeholder="Bearer 令牌"
            @keyup.enter="saveToken"
          />
          <n-button
            size="tiny"
            block
            style="margin-top: 6px"
            @click="saveToken"
          >
            保存令牌
          </n-button>
        </div>
      </n-layout-sider>

      <n-layout-content content-style="padding: 20px 24px">
        <div
          v-if="store.error && !store.overview"
          style="margin-bottom: 16px"
        >
          <n-tag
            type="error"
            :bordered="false"
          >
            {{ store.error }}
          </n-tag>
          <n-button
            size="small"
            style="margin-left: 8px"
            @click="store.refreshAll()"
          >
            重试
          </n-button>
        </div>
        <RouterView />
      </n-layout-content>
    </n-layout>
  </n-layout>
</template>
