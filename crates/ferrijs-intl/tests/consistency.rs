//! What holds for the formatters whatever Node gives.
mod support;

/// `format` has ways of its own to the text that `formatToParts` gives in pieces.
#[test]
fn numbers_are_formatted_as_their_parts() {
  let source = r"(() => {
      const out = [];
      const values = [0, -0, 0.5, -1, 999.995, 1234.5, -12345.678, 1234567.891, 1e21, 1e-7, NaN, Infinity, -Infinity, 123456789012345678901234567890n];
      for (const locale of ['en-US', 'de-DE', 'es-ES', 'fr-FR', 'hi-IN', 'ar-EG', 'ja-JP', 'pl-PL', 'he-IL', 'en-US-u-nu-thai', 'de-CH'])
        for (const extra of [{}, { useGrouping: false }, { useGrouping: 'always' }, { useGrouping: 'min2' }, { signDisplay: 'always' }, { signDisplay: 'never' }, { minimumFractionDigits: 0 }, { notation: 'compact' }, { numberingSystem: 'arab' }])
          for (const style of [{}, { style: 'percent' }, ...['symbol', 'narrowSymbol', 'code', 'name'].flatMap((currencyDisplay) => ['standard', 'accounting'].map((currencySign) => ({ style: 'currency', currency: 'EUR', currencyDisplay, currencySign }))), { style: 'currency', currency: 'JPY' }]) {
            const format = new Intl.NumberFormat(locale, { ...style, ...extra });
            for (const value of values) {
              const parts = format.formatToParts(value).map((part) => part.value).join('');
              if (format.format(value) !== parts) out.push([locale, style, extra, String(value), format.format(value), parts].map(String).join(' '));
            }
          }
      return out.slice(0, 5).join('\n');
    })()";
  support::check(&[(source, "")]);
}
