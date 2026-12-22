/** @type {import('tailwindcss').Config} */
export default {
  content: ["./index.html", "./src/**/*.{js,ts,jsx,tsx}"],
  theme: {
    extend: {
      colors: {
        surface: {
          primary: "color-mix(in srgb, var(--color-bg-primary) calc(<alpha-value> * 100%), transparent)",
          secondary: "color-mix(in srgb, var(--color-bg-secondary) calc(<alpha-value> * 100%), transparent)",
          tertiary: "color-mix(in srgb, var(--color-bg-tertiary) calc(<alpha-value> * 100%), transparent)",
        },
        content: {
          primary: "color-mix(in srgb, var(--color-text-primary) calc(<alpha-value> * 100%), transparent)",
          secondary: "color-mix(in srgb, var(--color-text-secondary) calc(<alpha-value> * 100%), transparent)",
        },
        border: "color-mix(in srgb, var(--color-border) calc(<alpha-value> * 100%), transparent)",
        "border-subtle": "color-mix(in srgb, var(--color-border-subtle) calc(<alpha-value> * 100%), transparent)",
        accent: {
          DEFAULT: "color-mix(in srgb, var(--color-accent) calc(<alpha-value> * 100%), transparent)",
          light: "color-mix(in srgb, var(--color-accent-light) calc(<alpha-value> * 100%), transparent)",
        },
        sidebar: {
          bg: "color-mix(in srgb, var(--color-sidebar-bg) calc(<alpha-value> * 100%), transparent)",
          border: "color-mix(in srgb, var(--color-sidebar-border) calc(<alpha-value> * 100%), transparent)",
        },
      },
    },
  },
  plugins: [],
};
