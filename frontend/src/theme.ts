// 视觉基线：agent-reference/visualization.md「工程冷静 · 深海蓝灰」Design Tokens

import { darkTheme, type GlobalThemeOverrides } from 'naive-ui'

export const tokens = {
  bgBase: '#0F1B26',
  bgRaise: '#172633',
  bgInset: '#0B141C',
  borderSoft: '#24384A',
  textPrimary: '#E4EEF5',
  textSecondary: '#93A7B8',
  textMuted: '#5C7285',
  accent: '#4DA3FF',
  accentSoft: '#1E3A5A',
  success: '#35C28A',
  warning: '#E3A63D',
  danger: '#E05E4F',
}

// Provider 能力域光谱色（棱镜折射 7 色谱，降饱和）
const SPECTRUM: Record<string, string> = {
  search: '#4DA3FF',
  finance: '#56B6C2',
  academic: '#46C0A8',
  government: '#9DBE4B',
  news: '#E3A63D',
  company: '#D4772F',
  patent: '#D4772F',
  business: '#D4772F',
  maps: '#A45CC2',
  academic_paper: '#46C0A8',
}

export function categoryColor(category: string): string {
  return SPECTRUM[category] ?? '#4DA3FF'
}

export const naiveDarkTheme = darkTheme

export const darkOverrides: GlobalThemeOverrides = {
  common: {
    bodyColor: tokens.bgBase,
    cardColor: tokens.bgRaise,
    modalColor: tokens.bgRaise,
    popoverColor: tokens.bgRaise,
    tableColor: tokens.bgRaise,
    tableHeaderColor: tokens.bgInset,
    inputColor: tokens.bgInset,
    actionColor: tokens.bgInset,
    hoverColor: '#1B2F40',
    borderColor: tokens.borderSoft,
    dividerColor: tokens.borderSoft,
    textColorBase: tokens.textPrimary,
    textColor1: tokens.textPrimary,
    textColor2: tokens.textSecondary,
    textColor3: tokens.textMuted,
    primaryColor: tokens.accent,
    primaryColorHover: '#6BB4FF',
    primaryColorPressed: '#3B8AE0',
    primaryColorSuppl: tokens.accent,
    successColor: tokens.success,
    successColorHover: '#4BD59E',
    successColorPressed: '#2AA574',
    successColorSuppl: tokens.success,
    warningColor: tokens.warning,
    warningColorHover: '#EFB954',
    warningColorPressed: '#C98F2F',
    warningColorSuppl: tokens.warning,
    errorColor: tokens.danger,
    errorColorHover: '#E97363',
    errorColorPressed: '#C94B3D',
    errorColorSuppl: tokens.danger,
    infoColor: tokens.accent,
    infoColorHover: '#6BB4FF',
    infoColorPressed: '#3B8AE0',
    infoColorSuppl: tokens.accent,
    borderRadius: '6px',
    borderRadiusSmall: '4px',
  },
  Card: {
    borderColor: tokens.borderSoft,
  },
}

// 明暗双主题约束（visualization.md 尾部）：系统浅色时反转基底，强调色不变
export const lightOverrides: GlobalThemeOverrides = {
  common: {
    bodyColor: '#F3F6F9',
    cardColor: '#FFFFFF',
    modalColor: '#FFFFFF',
    popoverColor: '#FFFFFF',
    tableColor: '#FFFFFF',
    tableHeaderColor: '#EEF2F6',
    inputColor: '#FFFFFF',
    borderColor: '#D6DFE8',
    textColorBase: '#0F1B26',
    textColor1: '#0F1B26',
    textColor2: '#3E5568',
    textColor3: '#5C7285',
    primaryColor: tokens.accent,
    primaryColorHover: '#3B8AE0',
    primaryColorPressed: '#2F76C2',
    primaryColorSuppl: tokens.accent,
    successColor: '#1FA575',
    warningColor: '#C9861F',
    errorColor: '#C94B3D',
    infoColor: tokens.accent,
    borderRadius: '6px',
    borderRadiusSmall: '4px',
  },
  Card: {
    borderColor: '#D6DFE8',
  },
}
