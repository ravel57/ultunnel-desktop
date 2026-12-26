<template>
	<div class="card">
		<div class="muted logsHint">{{ t('logsHint') }}</div>
		<button type="button" class="btn btn-ghost" @click="emit('openLogs')">
			{{ t('openLogs') }}
		</button>
		<div v-if="errorText" class="error">{{ errorText }}</div>
	</div>
</template>

<script setup lang="ts">
import type { TranslateFn } from '../types'

defineProps<{
	errorText: string
	t: TranslateFn
}>()

const emit = defineEmits<{
	openLogs: []
}>()
</script>

<style scoped>
.logsHint {
	margin-bottom: 14px;
}
</style>
