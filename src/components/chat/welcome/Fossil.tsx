import { memo, useId } from "react";

/** Esqueleto para la marca de Trex. Cada instancia conserva sus propios degradados. */
export default memo(function Fossil() {
  const id = useId();
  return <svg viewBox="0 0 480 172">
    <defs>
      <radialGradient id={`${id}-glow`}>
        <stop stopColor="var(--accent)" stopOpacity=".2" />
        <stop offset="1" stopColor="var(--accent)" stopOpacity="0" />
      </radialGradient>
    </defs>
    <ellipse cx="240" cy="84" fill={`url(#${id}-glow)`} rx="234" ry="87" />
    <path fill="var(--accent-strong)" d="M73 104h2v2h-2z" opacity=".2" />
    <path fill="var(--accent-strong)" d="M344 35h2v2h-2zM93 104h2v2h-2z" opacity=".1" />
    <path fill="var(--accent-strong)" d="M284 124h2v2h-2z" opacity=".3" />
    <path fill="var(--accent-strong)" d="M287 125h2v2h-2zm22-73h2v2h-2z" opacity=".1" />
    <path fill="var(--accent-strong)" d="M346 129h2v2h-2z" opacity=".2" />
    <path fill="var(--accent-strong)" d="M81 48h2v2h-2z" opacity=".1" />
    <path fill="var(--accent-strong)" d="M291 45h2v2h-2zm-87 37h2v2h-2z" opacity=".2" />
    <path fill="var(--accent-strong)" d="M178 114h2v2h-2z" opacity=".3" />
    <path fill="var(--accent-strong)" d="M339 120h2v2h-2z" opacity=".2" />
    <path fill="var(--accent-strong)" d="M104 60h2v2h-2zm226-20h2v2h-2zm-89 113h2v2h-2z" opacity=".1" />
    <path fill="var(--accent-strong)" d="M268 37h2v2h-2zm38 16h2v2h-2z" opacity=".2" />
    <path fill="var(--accent-strong)" d="M289 67h2v2h-2z" opacity=".3" />
    <path fill="var(--accent-strong)" d="M93 89h2v2h-2z" opacity=".2" />
    <path fill="var(--accent-strong)" d="M174 100h2v2h-2z" opacity=".5" />
    <path fill="var(--accent-strong)" d="M327 121h2v2h-2zM82 71h2v2h-2z" opacity=".2" />
    <path fill="var(--accent-strong)" d="M345 111h2v2h-2z" opacity=".3" />
    <path fill="var(--accent-strong)" d="M269 58h2v2h-2z" opacity=".2" />
    <path fill="var(--accent-strong)" d="M276 101h2v2h-2z" opacity=".4" />
    <path fill="var(--accent-strong)" d="M92 112h2v2h-2zm-1-63h2v2h-2z" opacity=".1" />
    <path fill="var(--accent-strong)" d="M165 66h2v2h-2z" opacity=".2" />
    <path fill="var(--accent-strong)" d="M334 56h2v2h-2z" opacity=".3" />
    <path fill="var(--accent-strong)" d="M409 61h2v2h-2z" opacity=".1" />
    <path fill="var(--accent-strong)" d="M406 89h2v2h-2z" opacity=".2" />
    <path fill="var(--accent-strong)" d="M53 107h2v2h-2z" opacity=".1" />
    <path fill="var(--accent-strong)" d="M313 92h2v2h-2z" opacity=".2" />
    <path fill="var(--accent-strong)" d="M58 96h2v2h-2z" opacity=".1" />
    <path fill="var(--accent-strong)" d="M263 102h2v2h-2z" opacity=".3" />
    <path fill="var(--accent-strong)" d="M233 109h2v2h-2zm84-79h2v2h-2zm-11 70h2v2h-2zM60 90h2v2h-2zm332-27h2v2h-2zm-176 44h2v2h-2z" opacity=".1" />
    <path fill="var(--accent-strong)" d="M326 125h2v2h-2z" opacity=".3" />
    <path fill="var(--accent-strong)" d="M87 114h2v2h-2zm221-38h2v2h-2zm-63-17h2v2h-2z" opacity=".2" />
    <path fill="var(--accent-strong)" d="M206 88h2v2h-2z" opacity=".3" />
    <path fill="var(--accent-strong)" d="M208 31h2v2h-2z" opacity=".2" />
    <path fill="var(--accent-strong)" d="M205 98h2v2h-2z" opacity=".4" />
    <path fill="var(--accent-strong)" d="M106 58h2v2h-2zm243 20h2v2h-2z" opacity=".2" />
    <path fill="var(--accent-strong)" d="M136 83h2v2h-2z" opacity=".4" />
    <path fill="var(--accent-strong)" d="M149 38h2v2h-2zm108 91h2v2h-2z" opacity=".2" />
    <path fill="var(--accent-strong)" d="M406 115h2v2h-2zM57 98h2v2h-2zm121-75h2v2h-2z" opacity=".1" />
    <path fill="var(--accent-strong)" d="M195 54h2v2h-2z" opacity=".4" />
    <path fill="var(--accent-strong)" d="M182 97h2v2h-2zm204-33h2v2h-2z" opacity=".2" />
    <path fill="var(--accent-strong)" d="M192 132h2v2h-2z" opacity=".3" />
    <path fill="var(--accent-strong)" d="M264 96h2v2h-2z" opacity=".1" />
    <path fill="var(--accent-strong)" d="M285 41h2v2h-2zm-71 60h2v2h-2z" opacity=".3" />
    <path fill="var(--accent-strong)" d="M349 127h2v2h-2z" opacity=".2" />
    <path fill="var(--accent-strong)" d="M383 63h2v2h-2z" opacity=".1" />
    <path fill="var(--accent-strong)" d="M367 122h2v2h-2z" opacity=".2" />
    <path fill="var(--accent-strong)" d="M189 70h2v2h-2z" opacity=".1" />
    <path fill="var(--accent-strong)" d="M150 134h2v2h-2z" opacity=".2" />
    <path fill="var(--accent-strong)" d="M401 91h2v2h-2z" opacity=".1" />
    <path fill="var(--accent-strong)" d="M391 105h2v2h-2z" opacity=".2" />
    <path fill="var(--accent-strong)" d="M426 104h2v2h-2zm-55-18h2v2h-2zM248 46h2v2h-2zm-89 93h2v2h-2zm22-46h2v2h-2zm222-20h2v2h-2zM239 25h2v2h-2z" opacity=".1" />
    <path fill="var(--accent-strong)" d="M117 105h2v2h-2z" opacity=".3" />
    <path fill="var(--accent-strong)" d="M215 57h2v2h-2z" opacity=".4" />
    <path fill="var(--accent-strong)" d="M217 121h2v2h-2z" opacity=".2" />
    <path fill="var(--accent-strong)" d="M159 97h2v2h-2zm86-43h2v2h-2zM139 64h2v2h-2zm173 5h2v2h-2z" opacity=".1" />
    <path fill="var(--accent-strong)" d="M224 43h2v2h-2z" opacity=".3" />
    <path fill="var(--accent-strong)" d="M395 47h2v2h-2z" opacity=".1" />
    <path fill="var(--accent-strong)" d="M266 100h2v2h-2z" opacity=".4" />
    <path fill="var(--accent-strong)" d="M186 62h2v2h-2z" opacity=".2" />
    <path fill="var(--accent-strong)" d="M150 104h2v2h-2z" opacity=".1" />
    <path fill="var(--accent-strong)" d="M188 102h2v2h-2z" opacity=".4" />
    <path fill="var(--accent-strong)" d="M110 119h2v2h-2zm297-32h2v2h-2zM97 63h2v2h-2zm64-4h2v2h-2zm96-40h2v2h-2z" opacity=".1" />
    <path fill="var(--accent-strong)" d="M177 100h2v2h-2z" opacity=".3" />
    <path fill="var(--accent-strong)" d="M290 147h2v2h-2zM132 63h2v2h-2z" opacity=".1" />
    <path fill="var(--accent-strong)" d="M128 42h2v2h-2z" opacity=".2" />
    <path fill="var(--accent-strong)" d="M250 55h2v2h-2z" opacity=".4" />
    <path fill="var(--accent-strong)" d="M356 56h2v2h-2z" opacity=".1" />
    <path fill="var(--accent-strong)" d="M256 104h2v2h-2z" opacity=".5" />
    <path fill="none" stroke="var(--accent-strong)" strokeDasharray="3 5" strokeLinecap="round" strokeLinejoin="round" d="M43 112c70 3 93-34 155-29s84 37 145 29 67-17 93-14" opacity=".1" />
    <path fill="none" stroke="var(--accent-strong)" strokeDasharray="3 5" strokeLinecap="round" strokeLinejoin="round" d="M43 118c70 3 93-34 155-29s84 37 145 29 67-17 93-14" opacity=".1" />
    <path fill="none" stroke="var(--accent-strong)" strokeDasharray="3 5" strokeLinecap="round" strokeLinejoin="round" d="M43 124c70 3 93-34 155-29s84 37 145 29 67-17 93-14" opacity=".1" />
    <path fill="none" stroke="var(--accent-strong)" strokeDasharray="3 5" strokeLinecap="round" strokeLinejoin="round" d="M43 130c70 3 93-34 155-29s84 37 145 29 67-17 93-14" opacity=".1" />
    <path fill="none" stroke="var(--accent-strong)" strokeLinecap="round" strokeLinejoin="round" strokeWidth="1.2" d="M68 146h342m-346 0h-6m358 0h9m-245 4h100m-79 4h18m4 0h42" opacity=".6" />
    <path fill="none" stroke="var(--accent-strong)" strokeLinecap="round" strokeLinejoin="round" d="M92 146v-6m10 6v-3m10 3v-3m10 3v-3m10 3v-3m10 3v-6m10 6v-3m10 3v-3m10 3v-3m10 3v-3m10 3v-6m10 6v-3m10 3v-3m10 3v-3m10 3v-3m10 3v-6m10 6v-3m10 3v-3m10 3v-3m10 3v-3m10 3v-6m10 6v-3m10 3v-3m10 3v-3m10 3v-3m10 3v-6m10 6v-3m10 3v-3m10 3v-3" opacity=".3" />
    <g shapeRendering="geometricPrecision">
      <path fill="none" stroke="var(--far-bone)" strokeLinecap="round" strokeLinejoin="round" strokeWidth="7" d="m232 76 29 27" />
      <path fill="none" stroke="var(--far-bone)" strokeLinecap="round" strokeLinejoin="round" strokeWidth="6.1" d="m234.2 73.6-4.4 4.8m33.4 22.2-4.4 4.8" />
      <path fill="none" stroke="var(--far-bone)" strokeLinecap="round" strokeLinejoin="round" strokeWidth="6" d="m259 106-20 13" />
      <path fill="none" stroke="var(--far-bone)" strokeLinecap="round" strokeLinejoin="round" strokeWidth="5.2" d="m260.5 108.3-3-4.6m-17 17.6-3-4.6" />
      <path fill="none" stroke="var(--far-bone)" strokeLinecap="round" strokeLinejoin="round" strokeWidth="5" d="m239 122 12 18" />
      <path fill="none" stroke="var(--far-bone)" strokeLinecap="round" strokeLinejoin="round" strokeWidth="4.3" d="m241 120.7-4 2.6m16 15.4-4 2.6" />
      <path fill="none" stroke="var(--far-bone)" strokeLinecap="round" strokeLinejoin="round" strokeWidth="3" d="m251 141 25 2" />
      <path fill="none" stroke="var(--far-bone)" strokeLinecap="round" strokeLinejoin="round" strokeWidth="2.6" d="m251.1 139.6-.2 2.8m25.2-.8-.2 2.8" />
      <path fill="none" stroke="var(--far-bone)" strokeLinecap="round" strokeLinejoin="round" strokeWidth="3" d="m296 66 19 16" />
      <path fill="none" stroke="var(--far-bone)" strokeLinecap="round" strokeLinejoin="round" strokeWidth="2.6" d="m296.9 65-1.8 2m20.8 14-1.8 2" />
      <path fill="none" stroke="var(--far-bone)" strokeLinecap="round" strokeLinejoin="round" strokeWidth="2.5" d="m317 82 9-5" />
      <path fill="none" stroke="var(--far-bone)" strokeLinecap="round" strokeLinejoin="round" strokeWidth="2.2" d="m316.4 81 1.2 2m7.8-7 1.2 2" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="1.7" d="m327 77 6 4" />
      <path fill="none" stroke="currentColor" strokeDasharray=".8 6" strokeLinecap="round" strokeLinejoin="round" strokeWidth="6" d="M58 63c54 35 104-1 155-8 41-6 60 10 83-7l16-13" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="1.5" d="M58 63c54 35 104-1 155-8 41-6 60 10 83-7l16-13" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="2.4" d="M98 73h-1.7m7.7 0h-1.7m7.7-.4h-1.7m7.7-.6-1.7-.5m7.7-.5-1.7-1m7.7 0-1.7-1.6m7.7.2-1.7-2.1m7.7.5-1.7-2.6m7.7 1-1.7-3.2m7.7 1.5-1.7-3.8M158 62l-1.7-4.4m7.7 2.6-1.7-4.9m7.7 3.2-1.7-5.4M176 57l-1.7-6m7.7 4.5-1.7-6.5m7.7 5.3-1.7-7m7.7 6-1.7-7.5m7.7 6.8-1.7-8.1m7.7 7.6-1.7-8.6M212 52l-1.7-9.2m7.7 9-1.7-9.8m7.7 9.5-1.7-10.3m7.7 10.1-1.7-10.8m7.7 10.9-1.7-10.6M242 52l-1.7-10.2m7.7 10.6-1.7-9.5M254 53l-1.7-9m7.7 9.5-1.7-8.5m7.7 9-1.7-8m7.7 8.5-1.7-7.4M278 55l-1.7-6.8M284 55l-1.7-6.2m7.7 3.3-1.7-5.7m7.7 2.8-1.7-5.2m7.7 2.2-1.7-4.6m7.7 1.7-1.7-4.1" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="3.4" d="M228 56q-13 26 16 38" opacity=".9" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="3.4" d="M236 56q-13 25 14 37.7" opacity=".9" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="3.4" d="M244 56q-13 24 12 36.7" opacity=".9" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="3.4" d="M252 56q-13 23 10 35.1" opacity=".9" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="3.4" d="M260 58q-13 22 8 32.9" opacity=".9" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="3.4" d="M268 58q-13 21 6 30" opacity=".9" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="3.4" d="M276 58q-13 20 4 26.5" opacity=".9" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="3.4" d="M284 58q-13 19 2 22.3" opacity=".9" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="4" d="m284 57-18 16" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="3.5" d="m285.2 58.4-2.4-2.8m-15.6 18.8-2.4-2.8" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="4" d="m288 65 9 21" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="3.5" d="m289.7 64.3-3.4 1.4m12.4 19.6-3.4 1.4" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="3" d="m299 87 13-5" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="2.6" d="m298.5 85.7 1 2.6m12-7.6 1 2.6" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="2" d="m313 82 7 3" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="1.6" d="m312 83 5 5" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="4" d="M196 61q15-10 38 1l-9 8-23-1Z" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="6" d="m210 71-20 29" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="5.2" d="m212.3 72.6-4.6-3.2m-15.4 32.2-4.6-3.2" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="8" d="m213 70 19 30" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="7" d="m216.1 68-6.2 4m25.2 26-6.2 4" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="6" d="m230 104-29 21" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="5.2" d="m231.6 106.2-3.2-4.4m-25.8 25.4-3.2-4.4" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="5" d="m200 128 8 13" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="4.3" d="m202 126.8-4 2.4m12 10.6-4 2.4" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="3" d="m208 142 25 1" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="2.6" d="M208 140.6v2.8m25-1.8v2.8" />
      <circle cx="213" cy="68" r="8" fill="currentColor" />
      <circle cx="213" cy="68" r="3" fill="var(--far-bone)" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="5" d="m296 46 17-12" />
      <path fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="4.3" d="m294.7 44.1 2.6 3.8m14.4-15.8 2.6 3.8" />
      <path fill="none" stroke="var(--accent-strong)" strokeLinecap="round" strokeLinejoin="round" d="M82 45H55v15m337 25h17V70M58 89v6h19m184-66h15v-8m115 4h8v11" opacity=".6" />
      <path fill="none" stroke="var(--accent-strong)" strokeLinecap="round" strokeLinejoin="round" strokeWidth="1.4" d="M89 44h7m-3.5-3.5v7M391 110h7m-3.5-3.5v7M141 119h7m-3.5-3.5v7M182 38h7m-3.5-3.5v7M303 110h7m-3.5-3.5v7" />
    </g>
  </svg>;
});
