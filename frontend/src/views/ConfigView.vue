<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useDialog, useMessage } from 'naive-ui'
import { useAdminStore } from '../stores/admin'

const store = useAdminStore()
const message = useMessage()
const dialog = useDialog()
const reloading = ref(false)

const configText = computed(() => {
  if (!store.config) return '(尚未加载，点击「刷新」重试)'
  return JSON.stringify(store.config, null, 2)
})

const providerSummary = computed(() => {
  if (!store.config) return []
  return store.config.providers.map((provider) => ({
    id: provider.id,
    title: provider.title,
    available: provider.available,
  }))
})

onMounted(() => {
  store.loadConfig()
})

function confirmReload() {
  dialog.warning({
    title: '确认重载配置',
    content:
      '将从运行目录重新读取 .env / stdio_providers.json 并重建运行时（AppRuntime::from_config），期间进行中的请求不受影响。',
    positiveText: '重载',
    negativeText: '取消',
    onPositiveClick: async () => {
      reloading.value = true
      try {
        await store.reloadConfig()
        message.success('配置已重载，正在刷新面板状态')
        await store.refreshAll()
      } catch (error) {
        message.error(`重载失败：${error instanceof Error ? error.message : String(error)}`)
      } finally {
        reloading.value = false
      }
    },
  })
}
</script>

<template>
  <div>
    <n-card
      size="small"
      class="page-block"
    >
      <div class="card-title-row">
        <span style="font-weight: 600">配置快照（redacted，脱敏）</span>
        <span style="color: var(--text-muted); font-size: 11px">
          只读视图 · 改 .env 后点「重载配置」生效，不支持在线写回
        </span>
      </div>
      <n-descriptions
        v-if="store.config"
        bordered
        :column="2"
        size="small"
        label-placement="left"
        style="margin-bottom: 12px"
      >
        <n-descriptions-item label="host:port">
          {{ store.config.host }}:{{ store.config.port }}
        </n-descriptions-item>
        <n-descriptions-item label="面板端口">
          {{ store.config.admin_port }}
        </n-descriptions-item>
        <n-descriptions-item label="路由模式">
          {{ store.config.routing_mode }}
        </n-descriptions-item>
        <n-descriptions-item label="代理模式">
          {{ store.config.proxy_mode }}
        </n-descriptions-item>
        <n-descriptions-item label="Redis">
          {{ store.config.redis_enabled ? '已启用' : '未配置' }}
        </n-descriptions-item>
        <n-descriptions-item label="指标开关">
          {{ store.config.metrics_enabled ? '开启' : '关闭' }}
        </n-descriptions-item>
      </n-descriptions>

      <n-button
        type="warning"
        :loading="reloading"
        @click="confirmReload"
      >
        重载配置（config/reload）
      </n-button>
    </n-card>

    <n-card
      size="small"
      class="page-block"
    >
      <div class="card-title-row">
        <span style="font-weight: 600">Provider 目录（快照内 {{ providerSummary.length }} 项）</span>
      </div>
      <n-list
        bordered
        size="small"
      >
        <n-list-item
          v-for="item in providerSummary"
          :key="item.id"
        >
          <span style="display: inline-flex; gap: 8px; align-items: center">
            <span
              :style="{
                width: '8px',
                height: '8px',
                borderRadius: '50%',
                background: item.available ? 'var(--accent)' : 'var(--text-muted)',
                display: 'inline-block',
              }"
            />
            <span class="mono">{{ item.id }}</span>
            <span style="color: var(--text-secondary)">{{ item.title }}</span>
          </span>
        </n-list-item>
      </n-list>
    </n-card>

    <n-card size="small">
      <pre class="json-view">{{ configText }}</pre>
    </n-card>
  </div>
</template>
