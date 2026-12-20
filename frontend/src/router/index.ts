import { createRouter, createWebHashHistory } from 'vue-router'
import MainLayout from '../layouts/MainLayout.vue'
import HomePage from '../pages/HomePage.vue'
import RemoteSessionPage from '../pages/RemoteSessionPage.vue'
import DevicesPage from '../pages/DevicesPage.vue'
import ContactsPage from '../pages/ContactsPage.vue'
import RecentSessionsPage from '../pages/RecentSessionsPage.vue'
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
          name: 'devices',
          component: DevicesPage,
          meta: { title: 'Mis dispositivos' },
        },
        {
          path: 'contacts',
          name: 'contacts',
          component: ContactsPage,
          meta: { title: 'Contactos' },
        },
        {
          path: 'recent',
          name: 'recent',
          component: RecentSessionsPage,
          meta: { title: 'Sesiones recientes' },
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
