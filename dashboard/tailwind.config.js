/** @type {import('tailwindcss').Config} */
export default {
  darkMode: "class",
  content: ["./index.html", "./src/**/*.{js,ts,jsx,tsx}"],
  theme: {
    extend: {
      // Neutrals come from CSS variables so the light theme can invert the scale
      // (see styles/globals.css): slate-950 <-> slate-50, and "white" becomes the
      // dark ink colour. Accent colours (sky, violet, rose...) are unchanged.
      colors: {
        white: "rgb(var(--c-white) / <alpha-value>)",
        slate: Object.fromEntries(
          [50, 100, 200, 300, 400, 500, 600, 700, 800, 900, 950].map((n) => [
            n,
            `rgb(var(--slate-${n}) / <alpha-value>)`,
          ]),
        ),
      },
      fontFamily: {
        mono: ["JetBrains Mono", "monospace"],
        sans: ["Inter", "system-ui", "sans-serif"],
      },
      keyframes: {
        "fade-in": {
          from: { opacity: "0", transform: "translateY(4px)" },
          to: { opacity: "1", transform: "translateY(0)" },
        },
        "slide-in": {
          from: { transform: "translateX(-100%)" },
          to: { transform: "translateX(0)" },
        },
      },
      animation: {
        "fade-in": "fade-in 220ms ease-out both",
        "slide-in": "slide-in 200ms ease-out both",
      },
    },
  },
  plugins: [],
};
