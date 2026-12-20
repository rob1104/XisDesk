<script setup lang="ts">
defineProps<{
  title: string
  phase: string
  description: string
  icon: string
}>()
</script>

<template>
  <q-card flat bordered>
    <q-card-section class="row items-center q-gutter-md">
      <q-icon :name="icon" size="36px" color="primary" />
      <div class="col">
        <div class="row items-center q-gutter-sm">
          <div class="text-h6">{{ title }}</div>
          <q-badge outline color="info" :label="phase" />
        </div>
        <div class="text-body2 text-grey q-mt-xs">{{ description }}</div>
      </div>
    </q-card-section>
  </q-card>
</template>
