import { createRouter, createWebHashHistory } from 'vue-router'
import OverviewView from '../views/OverviewView.vue'

// hash 路由：embed 后任意路径直链都由 rust 侧 spa_index 兜底
export const router = createRouter({
  history: createWebHashHistory(),
  routes: [
    { path: '/', name: 'overview', component: OverviewView, meta: { title: '总览' } },
    {
      path: '/providers',
      name: 'providers',
      component: () => import('../views/ProvidersView.vue'),
      meta: { title: 'Provider' },
    },
    {
      path: '/stdio',
      name: 'stdio',
      component: () => import('../views/StdioView.vue'),
      meta: { title: 'stdio 工具' },
    },
    {
      path: '/tools',
      name: 'tools',
      component: () => import('../views/ToolsView.vue'),
      meta: { title: '工具全览' },
    },
    { path: '/keys', name: 'keys', component: () => import('../views/KeysView.vue'), meta: { title: 'Key 管理' } },
    {
      path: '/cache',
      name: 'cache',
      component: () => import('../views/CacheView.vue'),
      meta: { title: '缓存' },
    },
    {
      path: '/config',
      name: 'config',
      component: () => import('../views/ConfigView.vue'),
      meta: { title: '配置' },
    },
    {
      path: '/metrics',
      name: 'metrics',
      component: () => import('../views/MetricsView.vue'),
      meta: { title: '指标' },
    },
  ],
})

router.afterEach((to) => {
  const title = to.meta.title as string | undefined
  document.title = title ? `${title} · MCP Prism 管理台` : 'MCP Prism 管理台'
})
