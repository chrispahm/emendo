// Pure logic of the settings and the appearance, kept free of the DOM so
// it can be tested with `npm test`.

/** The OS whose design tokens apply; `override` (from `?os=`) wins when valid. */
export function detectOs(userAgent, override) {
  if (override === "macos" || override === "windows") return override;
  return /Windows/.test(userAgent) ? "windows" : "macos";
}

const channel = (hex, offset) => {
  const value = parseInt(hex.slice(offset, offset + 2), 16) / 255;
  return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
};

/** WCAG relative luminance of a `#rrggbb` colour. */
function luminance(hex) {
  return 0.2126 * channel(hex, 1) + 0.7152 * channel(hex, 3) + 0.0722 * channel(hex, 5);
}

/**
 * Text colour on an accent-filled control: white, as the OS draws it, unless
 * the accent is too pale for white to reach 3:1 (yellow, light graphite).
 */
export function textOnAccent(hex) {
  const whiteContrast = 1.05 / (luminance(hex) + 0.05);
  return whiteContrast >= 3 ? "#ffffff" : "#000000";
}
