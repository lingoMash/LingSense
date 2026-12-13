<script setup lang="ts"></script>

<template>
  <n-el
    tag="div"
    class="el p-3 cursor-pointer rounded"
  >
    <n-flex
      align="center"
      :wrap="false"
      class="h-full"
    >
      <slot />
    </n-flex>
  </n-el>
</template>

<style scoped>
  .el {
    color: var(--text-color-2);
    transition: 0.3s var(--cubic-bezier-ease-in-out);
  }
  .el:hover {
    background-color: var(--button-color-2-hover);
    color: var(--text-color-1);
  }
</style>
