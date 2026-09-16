<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { darkOverrides, lightOverrides, naiveDarkTheme } from './theme'
import AppShell from './components/AppShell.vue'

// 明暗双主题：跟随系统 prefers-color-scheme（visualization.md 双主题约束）
const prefersLight = ref(false)
let mediaQuery: MediaQueryList | null = null
const onMediaChange = (event: MediaQueryListEvent) => {
  prefersLight.value = event.matches
}

onMounted(() => {
  if (typeof window.matchMedia === 'function') {
    mediaQuery = window.matchMedia('(prefers-color-scheme: light)')
    prefersLight.value = mediaQuery.matches
    mediaQuery.addEventListener('change', onMediaChange)
  }
})

onBeforeUnmount(() => {
  mediaQuery?.removeEventListener('change', onMediaChange)
})

const isLight = computed(() => prefersLight.value)
const theme = computed(() => (isLight.value ? null : naiveDarkTheme))
const overrides = computed(() => (isLight.value ? lightOverrides : darkOverrides))
</script>

<template>
  <n-config-provider
    :theme="theme"
    :theme-overrides="overrides"
  >
    <n-global-style />
    <n-message-provider>
      <n-dialog-provider>
        <AppShell />
      </n-dialog-provider>
    </n-message-provider>
  </n-config-provider>
</template>
