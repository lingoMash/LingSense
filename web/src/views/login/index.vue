<script setup lang="ts">
import { Login } from './components'

const appName = import.meta.env.VITE_APP_NAME
const { t } = useI18n()

const points = computed(() => [
  t('login.brandPoint1'),
  t('login.brandPoint2'),
  t('login.brandPoint3'),
])
</script>

<template>
  <n-el class="login-shell">
    <section class="login-brand">
      <div class="brand-grid" />
      <div class="brand-glow brand-glow--a" />
      <div class="brand-glow brand-glow--b" />
      <div class="brand-inner">
        <div class="brand-kicker">
          <span class="brand-line" />
          {{ t('login.brandKicker') }}
        </div>
        <h1 class="brand-title">
          {{ appName }}
        </h1>
        <p class="brand-tagline">
          {{ t('login.brandTagline') }}
        </p>
        <ul class="brand-points">
          <li v-for="(point, index) in points" :key="point">
            <span class="point-index">{{ String(index + 1).padStart(2, '0') }}</span>
            <span>{{ point }}</span>
          </li>
        </ul>
        <div class="brand-meta">
          <span class="brand-dot" />
          <span>{{ t('login.brandFootnote') }}</span>
        </div>
      </div>
    </section>

    <section class="login-panel">
      <div class="login-toolbar">
        <DarkModeSwitch />
        <LangsSwitch />
      </div>

      <div class="login-card">
        <div class="login-card-head">
          <span class="login-mark">
            <SvgIconsLogo />
          </span>
          <div class="login-card-title">
            <h2>{{ appName }}</h2>
            <p>{{ t('login.signInTitle') }}</p>
          </div>
        </div>
        <Login class="login-form" />
      </div>

      <p class="login-footer">
        {{ t('login.brandFootnote') }}
      </p>
    </section>
  </n-el>
</template>

<style scoped>
.login-shell {
  display: grid;
  grid-template-columns: minmax(0, 1.08fr) minmax(420px, 0.92fr);
  min-height: 100vh;
  background: var(--body-color);
}

.login-brand {
  position: relative;
  display: flex;
  align-items: center;
  overflow: hidden;
  color: #eaf7ef;
  background:
    radial-gradient(120% 90% at 12% 8%, rgba(66, 220, 150, 0.24), transparent 55%),
    radial-gradient(90% 80% at 92% 92%, rgba(12, 122, 67, 0.45), transparent 60%),
    linear-gradient(155deg, #072a1c 0%, #0b3d28 46%, #072a1c 100%);
}

.brand-grid {
  position: absolute;
  inset: 0;
  background-image:
    linear-gradient(rgba(255, 255, 255, 0.045) 1px, transparent 1px),
    linear-gradient(90deg, rgba(255, 255, 255, 0.045) 1px, transparent 1px);
  background-size: 46px 46px;
  mask-image: radial-gradient(120% 90% at 30% 20%, #000 20%, transparent 78%);
}

.brand-glow {
  position: absolute;
  border-radius: 50%;
  filter: blur(70px);
  pointer-events: none;
}

.brand-glow--a {
  top: -120px;
  left: -80px;
  width: 360px;
  height: 360px;
  background: rgba(54, 173, 106, 0.32);
}

.brand-glow--b {
  right: -120px;
  bottom: -140px;
  width: 420px;
  height: 420px;
  background: rgba(16, 185, 129, 0.18);
}

.brand-inner {
  position: relative;
  z-index: 1;
  display: flex;
  flex-direction: column;
  justify-content: center;
  width: 100%;
  max-width: 660px;
  min-height: 100vh;
  padding: 72px 76px;
}

.brand-kicker {
  display: flex;
  gap: 12px;
  align-items: center;
  font-size: 12px;
  font-weight: 500;
  color: rgba(234, 247, 239, 0.66);
  letter-spacing: 0.18em;
  text-transform: uppercase;
}

.brand-line {
  width: 34px;
  height: 1px;
  background: rgba(127, 224, 170, 0.7);
}

.brand-title {
  margin: 22px 0 0;
  font-size: clamp(42px, 4.4vw, 58px);
  font-weight: 700;
  line-height: 1.05;
  letter-spacing: -0.035em;
}

.brand-tagline {
  max-width: 30em;
  margin: 20px 0 0;
  font-size: 17px;
  line-height: 1.75;
  color: rgba(234, 247, 239, 0.72);
}

.brand-points {
  padding: 0;
  margin: 44px 0 0;
  list-style: none;
}

.brand-points li {
  display: flex;
  gap: 18px;
  align-items: baseline;
  padding: 15px 0;
  font-size: 14px;
  color: rgba(234, 247, 239, 0.84);
  border-top: 1px solid rgba(255, 255, 255, 0.1);
}

.brand-points li:last-child {
  border-bottom: 1px solid rgba(255, 255, 255, 0.1);
}

.point-index {
  font-family: var(--font-family-mono);
  font-size: 11px;
  color: #7fe0aa;
  letter-spacing: 0.08em;
}

.brand-meta {
  display: flex;
  gap: 10px;
  align-items: center;
  margin-top: 48px;
  font-size: 12px;
  color: rgba(234, 247, 239, 0.52);
  letter-spacing: 0.02em;
}

.brand-dot {
  width: 6px;
  height: 6px;
  background: #42dc96;
  border-radius: 50%;
  box-shadow: 0 0 0 4px rgba(66, 220, 150, 0.16);
  animation: brand-pulse 2.4s ease-in-out infinite;
}

.login-panel {
  position: relative;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  padding: 56px 40px;
  background:
    radial-gradient(80% 60% at 100% 0%, rgba(24, 160, 88, 0.06), transparent 60%),
    var(--body-color);
}

.login-toolbar {
  position: absolute;
  top: 24px;
  right: 28px;
  display: flex;
  gap: 6px;
  align-items: center;
  font-size: 18px;
}

.login-card {
  width: min(408px, 100%);
  padding: 34px 34px 30px;
  background: var(--card-color);
  border: 1px solid var(--border-color);
  border-radius: 18px;
  box-shadow: 0 24px 64px rgba(20, 40, 30, 0.08);
}

.login-card-head {
  display: flex;
  gap: 14px;
  align-items: center;
}

.login-mark {
  display: flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: center;
  width: 42px;
  height: 42px;
  color: #fff;
  background: linear-gradient(135deg, var(--primary-color), var(--primary-color-pressed));
  border-radius: 12px;
  box-shadow: 0 8px 18px rgba(24, 160, 88, 0.24);
}

.login-mark :deep(svg) {
  width: 24px;
  height: 24px;
}

.login-card-title h2 {
  margin: 0;
  font-size: 20px;
  font-weight: 600;
  line-height: 1.2;
  color: var(--text-color-1);
  letter-spacing: -0.01em;
}

.login-card-title p {
  margin: 4px 0 0;
  font-size: 13px;
  color: var(--text-color-3);
}

.login-form {
  margin-top: 26px;
}

.login-footer {
  margin: 26px 0 0;
  font-size: 12px;
  color: var(--text-color-3);
}

@keyframes brand-pulse {
  0%,
  100% {
    box-shadow: 0 0 0 4px rgba(66, 220, 150, 0.16);
  }

  50% {
    box-shadow: 0 0 0 7px rgba(66, 220, 150, 0.08);
  }
}

@media (max-width: 1080px) {
  .brand-inner {
    padding: 56px 48px;
  }

  .login-brand {
    min-width: 0;
  }
}

@media (max-width: 900px) {
  .login-shell {
    grid-template-columns: 1fr;
  }

  .login-brand {
    display: none;
  }

  .login-panel {
    min-height: 100vh;
    padding: 72px 20px 40px;
  }
}

@media (prefers-reduced-motion: reduce) {
  .brand-dot {
    animation: none;
  }
}
</style>
