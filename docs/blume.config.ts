import { defineConfig } from "blume";

export default defineConfig({
  title: "raden",
  description: "A zero-dependency web framework for Rust and Blood",
  content: { root: "content" },
  github: { owner: "hatai", repo: "raden", dir: "docs" },
  deployment: { site: "https://hatai.github.io", base: "/raden" },
  i18n: {
    defaultLocale: "en",
    locales: [
      { code: "en", label: "English" },
      { code: "ja", label: "日本語" },
    ],
  },
});
