import type { GlobalThemeOverrides } from 'naive-ui'
import { colord } from 'colord'

/** 默认主色：保留当前 PC 端的绿色基因，只提升层次与质感。 */
export const DEFAULT_PRIMARY_COLOR = '#18A058'

/** 布局壳颜色：ProLayout 使用独立 CSS 变量，不经过 Naive 主题。 */
export const layoutColors = {
  light: {
    content: '#F3F6F3',
    surface: '#FFFFFF',
    border: '#E4EAE5',
    text: '#4B5B51',
  },
  dark: {
    content: '#0F1512',
    surface: '#151C18',
    border: '#27332C',
    text: '#B5C4BA',
  },
} as const

const FONT_FAMILY
  = '"HarmonyOS Sans SC", "MiSans", "PingFang SC", "Microsoft YaHei", "Segoe UI", system-ui, sans-serif'
const FONT_MONO
  = '"JetBrains Mono", "Cascadia Code", "SFMono-Regular", Consolas, "Liberation Mono", monospace'

interface SurfaceTokens {
  body: string
  card: string
  modal: string
  popover: string
  table: string
  input: string
  action: string
  hover: string
  pressed: string
  tag: string
  tab: string
  tableHeader: string
  border: string
  divider: string
  textBase: string
  text1: string
  text2: string
  text3: string
  textDisabled: string
  placeholder: string
  icon: string
  scrollbar: string
  scrollbarHover: string
  tableHover: string
  tableStriped: string
  button2: string
  button2Hover: string
  button2Pressed: string
  shadow1: string
  shadow2: string
  shadow3: string
  code: string
}

const lightSurfaces: SurfaceTokens = {
  body: '#F3F6F3',
  card: '#FFFFFF',
  modal: '#FFFFFF',
  popover: '#FFFFFF',
  table: '#FFFFFF',
  input: '#FFFFFF',
  action: '#EEF2EF',
  hover: '#F1F5F2',
  pressed: '#E7EDE8',
  tag: '#F4F7F4',
  tab: '#F4F7F4',
  tableHeader: '#F2F6F3',
  border: '#DCE5DE',
  divider: '#E8EEE9',
  textBase: '#1B2A22',
  text1: '#1B2A22',
  text2: '#4B5B51',
  text3: '#6B7C71',
  textDisabled: 'rgba(27, 42, 34, 0.28)',
  placeholder: 'rgba(27, 42, 34, 0.38)',
  icon: 'rgba(27, 42, 34, 0.38)',
  scrollbar: 'rgba(27, 42, 34, 0.18)',
  scrollbarHover: 'rgba(27, 42, 34, 0.30)',
  tableHover: 'rgba(24, 160, 88, 0.035)',
  tableStriped: 'rgba(27, 42, 34, 0.018)',
  button2: 'rgba(27, 42, 34, 0.05)',
  button2Hover: 'rgba(27, 42, 34, 0.09)',
  button2Pressed: 'rgba(27, 42, 34, 0.13)',
  shadow1: '0 1px 2px rgba(20, 40, 30, 0.04), 0 8px 24px rgba(20, 40, 30, 0.05)',
  shadow2: '0 4px 12px rgba(20, 40, 30, 0.08), 0 16px 40px rgba(20, 40, 30, 0.08)',
  shadow3: '0 8px 24px rgba(20, 40, 30, 0.10), 0 24px 64px rgba(20, 40, 30, 0.12)',
  code: '#F4F7F4',
}

const darkSurfaces: SurfaceTokens = {
  body: '#0F1512',
  card: '#151C18',
  modal: '#171F1B',
  popover: '#1A231E',
  table: '#151C18',
  input: '#101713',
  action: '#1B241F',
  hover: '#1F2A24',
  pressed: '#243128',
  tag: '#1C2620',
  tab: '#121915',
  tableHeader: '#18211C',
  border: '#2E3B33',
  divider: '#26322B',
  textBase: '#E6EEE8',
  text1: '#EAF2EC',
  text2: '#B5C4BA',
  text3: '#84968A',
  textDisabled: 'rgba(230, 238, 232, 0.28)',
  placeholder: 'rgba(230, 238, 232, 0.42)',
  icon: 'rgba(230, 238, 232, 0.42)',
  scrollbar: 'rgba(230, 238, 232, 0.16)',
  scrollbarHover: 'rgba(230, 238, 232, 0.28)',
  tableHover: 'rgba(255, 255, 255, 0.03)',
  tableStriped: 'rgba(255, 255, 255, 0.02)',
  button2: 'rgba(255, 255, 255, 0.06)',
  button2Hover: 'rgba(255, 255, 255, 0.10)',
  button2Pressed: 'rgba(255, 255, 255, 0.14)',
  shadow1: '0 1px 2px rgba(0, 0, 0, 0.35), 0 8px 24px rgba(0, 0, 0, 0.30)',
  shadow2: '0 4px 12px rgba(0, 0, 0, 0.40), 0 16px 40px rgba(0, 0, 0, 0.35)',
  shadow3: '0 8px 24px rgba(0, 0, 0, 0.45), 0 24px 64px rgba(0, 0, 0, 0.40)',
  code: '#111814',
}

/**
 * 生成指定模式的 Naive UI 主题覆盖。
 *
 * 主色由设置面板动态注入，其余 token 保持稳定；亮暗两套同时生成，
 * 保证切换模式与切换主色都不会丢失层次。
 */
export function buildThemeOverrides(
  mode: 'light' | 'dark',
  primaryColor: string = DEFAULT_PRIMARY_COLOR,
): GlobalThemeOverrides {
  const dark = mode === 'dark'
  const s = dark ? darkSurfaces : lightSurfaces
  const primary = colord(primaryColor)
  const primaryHover = primary.lighten(dark ? 0.12 : 0.08).toHex()
  const primaryPressed = primary.darken(0.08).toHex()
  const primarySuppl = primary.lighten(dark ? 0.18 : 0.1).toHex()
  const primarySoft = primary.alpha(dark ? 0.18 : 0.1).toRgbString()
  const primarySofter = primary.alpha(dark ? 0.26 : 0.16).toRgbString()
  const primaryRing = primary.alpha(0.18).toRgbString()

  return {
    common: {
      fontFamily: FONT_FAMILY,
      fontFamilyMono: FONT_MONO,
      fontWeightStrong: '600',
      fontSize: '14px',
      lineHeight: '1.6',
      borderRadius: '10px',
      borderRadiusSmall: '6px',
      heightSmall: '30px',
      heightMedium: '36px',
      heightLarge: '42px',
      primaryColor,
      primaryColorHover: primaryHover,
      primaryColorPressed: primaryPressed,
      primaryColorSuppl: primarySuppl,
      bodyColor: s.body,
      baseColor: s.card,
      cardColor: s.card,
      modalColor: s.modal,
      popoverColor: s.popover,
      tableColor: s.table,
      inputColor: s.input,
      actionColor: s.action,
      hoverColor: s.hover,
      pressedColor: s.pressed,
      tagColor: s.tag,
      tabColor: s.tab,
      tableHeaderColor: s.tableHeader,
      tableColorHover: s.tableHover,
      tableColorStriped: s.tableStriped,
      borderColor: s.border,
      dividerColor: s.divider,
      textColorBase: s.textBase,
      textColor1: s.text1,
      textColor2: s.text2,
      textColor3: s.text3,
      textColorDisabled: s.textDisabled,
      placeholderColor: s.placeholder,
      placeholderColorDisabled: dark ? 'rgba(230, 238, 232, 0.18)' : 'rgba(27, 42, 34, 0.18)',
      iconColor: s.icon,
      iconColorHover: dark ? 'rgba(230, 238, 232, 0.58)' : 'rgba(27, 42, 34, 0.54)',
      iconColorPressed: dark ? 'rgba(230, 238, 232, 0.70)' : 'rgba(27, 42, 34, 0.66)',
      closeIconColor: s.icon,
      scrollbarColor: s.scrollbar,
      scrollbarColorHover: s.scrollbarHover,
      scrollbarWidth: '6px',
      scrollbarHeight: '6px',
      scrollbarBorderRadius: '6px',
      buttonColor2: s.button2,
      buttonColor2Hover: s.button2Hover,
      buttonColor2Pressed: s.button2Pressed,
      codeColor: s.code,
      boxShadow1: s.shadow1,
      boxShadow2: s.shadow2,
      boxShadow3: s.shadow3,
    },
    Layout: {
      color: s.body,
      siderColor: s.card,
      headerColor: s.card,
      footerColor: s.body,
      siderBorderColor: s.border,
      headerBorderColor: s.border,
      footerBorderColor: s.border,
      textColor: s.text2,
    },
    Card: {
      color: s.card,
      borderColor: s.border,
      dividerColor: s.divider,
      borderRadius: '14px',
      titleTextColor: s.text1,
      textColor: s.text2,
      titleFontSizeMedium: '15px',
      titleFontWeight: '600',
      paddingMedium: '20px 22px',
      boxShadow: 'none',
    },
    Menu: {
      itemHeight: '40px',
      borderRadius: '8px',
      fontSize: '14px',
      groupTextColor: s.text3,
      itemTextColor: s.text2,
      itemTextColorHover: s.text1,
      itemTextColorActive: primaryColor,
      itemTextColorActiveHover: primaryColor,
      itemTextColorChildActive: primaryColor,
      itemTextColorChildActiveHover: primaryColor,
      itemIconColor: s.text2,
      itemIconColorHover: s.text1,
      itemIconColorActive: primaryColor,
      itemIconColorActiveHover: primaryColor,
      itemIconColorChildActive: primaryColor,
      itemIconColorChildActiveHover: primaryColor,
      itemColorHover: s.hover,
      itemColorActive: primarySoft,
      itemColorActiveHover: primarySofter,
      arrowColor: s.text3,
      arrowColorHover: s.text2,
      arrowColorActive: primaryColor,
      arrowColorChildActive: primaryColor,
    },
    DataTable: {
      borderRadius: '10px',
      borderColor: s.divider,
      thColor: s.tableHeader,
      thTextColor: s.text2,
      thFontWeight: '600',
      thColorHover: s.tableHeader,
      tdColor: s.table,
      tdTextColor: s.text2,
      tdColorHover: s.tableHover,
      tdColorStriped: s.tableStriped,
      fontSizeMedium: '13px',
    },
    Tabs: {
      tabColor: s.tab,
      tabBorderColor: s.border,
      tabBorderRadius: '8px',
      tabFontWeightActive: '600',
      barColor: primaryColor,
      tabTextColorActiveLine: primaryColor,
      tabTextColorHoverLine: primaryHover,
      tabTextColorActiveBar: primaryColor,
      tabTextColorHoverBar: primaryHover,
      tabTextColorActiveCard: primaryColor,
      tabTextColorHoverCard: primaryColor,
      paneTextColor: s.text2,
    },
    Button: {
      borderRadiusTiny: '5px',
      borderRadiusSmall: '6px',
      borderRadiusMedium: '8px',
      borderRadiusLarge: '10px',
      fontWeight: '500',
    },
    Input: {
      borderRadius: '8px',
      color: s.input,
      colorFocus: s.input,
      border: `1px solid ${s.border}`,
      borderHover: `1px solid ${primaryHover}`,
      borderFocus: `1px solid ${primaryColor}`,
      boxShadowFocus: `0 0 0 2px ${primaryRing}`,
      borderDisabled: `1px solid ${s.divider}`,
      colorDisabled: s.action,
    },
    Tag: {
      borderRadius: '6px',
      fontWeightStrong: '500',
    },
    Drawer: {
      borderRadius: '16px',
      bodyPadding: '20px 24px',
      headerPadding: '18px 24px',
      footerPadding: '16px 24px',
    },
    Dialog: {
      borderRadius: '16px',
    },
    Descriptions: {
      borderRadius: '10px',
      thColor: s.tableHeader,
      tdColor: s.card,
      borderColor: s.divider,
    },
    Alert: {
      borderRadius: '10px',
    },
    Dropdown: {
      borderRadius: '10px',
      color: s.popover,
      optionColorHover: s.hover,
    },
    Popover: {
      borderRadius: '12px',
      color: s.popover,
    },
    Pagination: {
      itemBorderRadius: '6px',
    },
    Empty: {
      textColor: s.text3,
    },
  }
}

/** 亮色主题覆盖。 */
export const lightThemeOverrides = buildThemeOverrides('light')

/** 暗色主题覆盖。 */
export const darkThemeOverrides = buildThemeOverrides('dark')
