import { createRouter, createWebHashHistory } from 'vue-router'
import MainLayout from '../layouts/MainLayout.vue'
import HomePage from '../pages/HomePage.vue'
import RemoteSessionPage from '../pages/RemoteSessionPage.vue'
import FileTransferPage from '../pages/FileTransferPage.vue'
import SettingsPage from '../pages/SettingsPage.vue'
import SecurityPage from '../pages/SecurityPage.vue'
import SystemInfoPage from '../pages/SystemInfoPage.vue'

const router = createRouter({
  history: createWebHashHistory(),
  routes: [
    {
      path: '/',
      component: MainLayout,
      children: [
        { path: '', name: 'home', component: HomePage, meta: { title: 'Inicio' } },
        {
          path: 'remote',
          name: 'remote',
          component: RemoteSessionPage,
          meta: { title: 'Conexión remota' },
        },
        {
          path: 'devices',
          redirect: { path: '/', query: { tab: 'devices' } },
        },
        {
          path: 'contacts',
          redirect: { path: '/', query: { tab: 'devices' } },
        },
        {
          path: 'recent',
          redirect: { path: '/', query: { tab: 'recent' } },
        },
        {
          path: 'files',
          name: 'files',
          component: FileTransferPage,
          meta: { title: 'Transferencia de archivos' },
        },
        {
          path: 'settings',
          name: 'settings',
          component: SettingsPage,
          meta: { title: 'Configuración' },
        },
        {
          path: 'security',
          name: 'security',
          component: SecurityPage,
          meta: { title: 'Seguridad' },
        },
        {
          path: 'system',
          name: 'system',
          component: SystemInfoPage,
          meta: { title: 'Información del sistema' },
        },
      ],
    },
  ],
})

export default router
