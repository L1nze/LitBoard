# CSL resources

The eleven styles in `styles/` and the English and Chinese locale files in `locales/` are byte-for-byte copies from LitBoard `v1.1.0`, under `vendor/citeproc/`. The style and locale files retain their contributor, source and license metadata. The bundled data is distributed under CC BY-SA 3.0. The original CPAL notice is included for provenance and covered the citeproc-js processor used by v1.1.0.

- [CSL styles upstream](https://github.com/citation-style-language/styles)
- [CSL locales upstream](https://github.com/citation-style-language/locales)
- [CC BY-SA 3.0](LICENSE.CC-BY-SA-3.0)
- [v1.1.0 citeproc-js license](LICENSE.CPAL)

At load time the parser treats two intentionally empty groups in each GB/T style as empty text and selects `container-title-short` for a short journal title when supplied. The files retain the original bytes.
