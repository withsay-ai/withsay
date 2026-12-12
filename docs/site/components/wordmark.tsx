// The withsay wordmark, as in website/index.html: the W-and-slash symbol, then with<b>say</b>.ai
// with a vermilion strike through "say". Styles are `.wm` in app/global.css.
export function Symbol({ className = 'sym' }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 64 64" aria-hidden="true">
      <path
        d="M5 15 14 46 23 23 32 46 41 15"
        fill="none"
        stroke="currentColor"
        strokeWidth="8"
        strokeLinejoin="miter"
        strokeMiterlimit="2"
      />
      <path d="M45.5 60 59.5 4" stroke="var(--verm)" strokeWidth="6.5" />
    </svg>
  );
}

export function Wordmark({ suffix }: { suffix?: string }) {
  return (
    <span className="wm" aria-label={suffix ? `withsay.ai ${suffix}` : 'withsay.ai'}>
      <Symbol />
      with<b>say</b>
      <i>.ai</i>
      {suffix && <span className="wm-tag">{suffix}</span>}
    </span>
  );
}
