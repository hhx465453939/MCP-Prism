<script setup lang="ts">
import { computed, h, onMounted, reactive, ref } from 'vue'
import { useDialog, useMessage } from 'naive-ui'
import type { DataTableColumns } from 'naive-ui'
import { useAdminStore } from '../stores/admin'
import { tokens } from '../theme'
import type { KeyRecord } from '../lib/types'

const store = useAdminStore()
const message = useMessage()
const dialog = useDialog()

const issueForm = reactive({ clientId: '', ttlSeconds: 3600 })
const rotateForm = reactive({ clientId: '', oldToken: '', ttlSeconds: 3600 })
const revokeForm = reactive({ mode: 'token', token: '', clientId: '' })
const submitting = ref(false)

onMounted(() => {
  store.loadKeys()
})

const aliveKeys = computed(() => store.keysList)

const keyColumns: DataTableColumns<KeyRecord> = [
  { title: 'client_id', key: 'client_id', render: (row) => h('span', { class: 'mono' }, row.client_id) },
  { title: '签发时间', key: 'issued_at', render: (row) => h('span', { class: 'mono' }, row.issued_at) },
  { title: '到期时间', key: 'expires_at', render: (row) => h('span', { class: 'mono' }, row.expires_at) },
]

async function issue() {
  if (!issueForm.clientId.trim()) {
    message.warning('请填写 client_id')
    return
  }
  submitting.value = true
  try {
    const { token } = await store.issueKey(issueForm.clientId.trim(), issueForm.ttlSeconds)
    showTokenOnce('签发成功', token)
    issueForm.clientId = ''
    store.loadKeys()
  } catch (error) {
    message.error(`签发失败：${errorText(error)}`)
  } finally {
    submitting.value = false
  }
}

async function rotate() {
  if (!rotateForm.clientId.trim() || !rotateForm.oldToken.trim()) {
    message.warning('请填写 client_id 与旧令牌')
    return
  }
  submitting.value = true
  try {
    const { token } = await store.rotateKey({
      client_id: rotateForm.clientId.trim(),
      old_token: rotateForm.oldToken.trim(),
      ttl_seconds: rotateForm.ttlSeconds,
    })
    showTokenOnce('轮换成功（旧令牌已撤销）', token)
    rotateForm.oldToken = ''
    store.loadKeys()
  } catch (error) {
    message.error(`轮换失败：${errorText(error)}`)
  } finally {
    submitting.value = false
  }
}

function revoke() {
  const input =
    revokeForm.mode === 'token'
      ? { token: revokeForm.token.trim() }
      : { client_id: revokeForm.clientId.trim() }
  if (!input.token && !input.client_id) {
    message.warning('请填写要撤销的令牌或 client_id')
    return
  }
  dialog.warning({
    title: '确认撤销',
    content:
      revokeForm.mode === 'token'
        ? '将按令牌签名撤销该 key，撤销后立即失效。'
        : `将撤销 client_id「${revokeForm.clientId}」名下全部 key，撤销后立即失效。`,
    positiveText: '撤销',
    negativeText: '取消',
    onPositiveClick: async () => {
      submitting.value = true
      try {
        await store.revokeKey(input)
        message.success('已撤销')
        revokeForm.token = ''
        store.loadKeys()
      } catch (error) {
        message.error(`撤销失败：${errorText(error)}`)
      } finally {
        submitting.value = false
      }
    },
  })
}

// 令牌明文只在签发/轮换响应中出现一次：模态框展示 + 复制，关闭后不再可取
function showTokenOnce(title: string, token: string) {
  let copied = false
  dialog.success({
    title,
    content: () =>
      h('div', {}, [
        h(
          'p',
          { style: { color: tokens.warning, fontSize: '12px', marginTop: '0' } },
          '令牌明文仅此一次展示，关闭后无法再次查看，请立即复制保存。',
        ),
        h('pre', { class: 'json-view', style: { userSelect: 'all' } }, token),
        h(
          'span',
          { style: { color: copied ? tokens.success : tokens.textMuted, fontSize: '12px' } },
          copied ? '已复制到剪贴板' : '',
        ),
      ]),
    positiveText: '复制令牌',
    negativeText: '关闭',
    onPositiveClick: () => {
      navigator.clipboard
        ?.writeText(token)
        .then(() => {
          copied = true
          message.success('令牌已复制')
        })
        .catch(() => message.warning('复制失败，请手动选择复制'))
    },
  })
}

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}
</script>

<template>
  <div>
    <n-grid
      :x-gap="14"
      :cols="2"
      item-responsive="true"
      responsive="screen"
    >
      <n-gi span="2 m:1">
        <n-card
          title="签发 wrapped key"
          size="small"
          class="page-block"
        >
          <n-form
            label-placement="left"
            label-width="100"
            size="small"
          >
            <n-form-item label="client_id">
              <n-input
                v-model:value="issueForm.clientId"
                placeholder="如 agent-cursor"
                @keyup.enter="issue"
              />
            </n-form-item>
            <n-form-item label="TTL（秒）">
              <n-input-number
                v-model:value="issueForm.ttlSeconds"
                :min="60"
                style="width: 100%"
              />
            </n-form-item>
            <n-button
              type="primary"
              :loading="submitting"
              @click="issue"
            >
              签发
            </n-button>
          </n-form>
        </n-card>

        <n-card
          title="轮换（rotate = 签发新 + 撤销旧）"
          size="small"
          class="page-block"
        >
          <n-form
            label-placement="left"
            label-width="100"
            size="small"
          >
            <n-form-item label="client_id">
              <n-input
                v-model:value="rotateForm.clientId"
                placeholder="同一 client_id"
              />
            </n-form-item>
            <n-form-item label="旧令牌">
              <n-input
                v-model:value="rotateForm.oldToken"
                type="password"
                show-password-on="click"
                placeholder="mcp_prism_v1:..."
              />
            </n-form-item>
            <n-form-item label="TTL（秒）">
              <n-input-number
                v-model:value="rotateForm.ttlSeconds"
                :min="60"
                style="width: 100%"
              />
            </n-form-item>
            <n-button
              type="warning"
              :loading="submitting"
              @click="rotate"
            >
              轮换
            </n-button>
          </n-form>
        </n-card>
      </n-gi>

      <n-gi span="2 m:1">
        <n-card
          title="撤销"
          size="small"
          class="page-block"
        >
          <n-form
            label-placement="left"
            label-width="100"
            size="small"
          >
            <n-form-item label="撤销方式">
              <n-radio-group v-model:value="revokeForm.mode">
                <n-radio value="token">
                  按令牌
                </n-radio>
                <n-radio value="client">
                  按 client_id
                </n-radio>
              </n-radio-group>
            </n-form-item>
            <n-form-item
              v-if="revokeForm.mode === 'token'"
              label="令牌"
            >
              <n-input
                v-model:value="revokeForm.token"
                type="password"
                show-password-on="click"
                placeholder="mcp_prism_v1:..."
              />
            </n-form-item>
            <n-form-item
              v-else
              label="client_id"
            >
              <n-input
                v-model:value="revokeForm.clientId"
                placeholder="撤销该 client 全部 key"
              />
            </n-form-item>
            <n-button
              type="error"
              :loading="submitting"
              @click="revoke"
            >
              撤销
            </n-button>
          </n-form>
        </n-card>

        <n-card
          size="small"
          class="page-block"
        >
          <div class="card-title-row">
            <span style="font-weight: 600">当前存活 key（{{ aliveKeys.length }}）</span>
            <n-button
              size="tiny"
              @click="store.loadKeys()"
            >
              刷新列表
            </n-button>
          </div>
          <n-data-table
            :columns="keyColumns"
            :data="aliveKeys"
            :row-key="(row: KeyRecord) => row.client_id + row.issued_at"
            size="small"
            :bordered="false"
            :single-line="false"
          />
          <div style="color: var(--text-muted); font-size: 11px; margin-top: 8px">
            仅展示内存账本中未过期且未撤销的 key；签名与令牌明文不展示。账本不持久化，重启后清空（与撤销表行为一致）。
          </div>
        </n-card>
      </n-gi>
    </n-grid>
  </div>
</template>
