import { memo, useId } from "react";

/** Paisaje en píxeles. Cada instancia conserva sus propios degradados. */
export default memo(function Horizon() {
  const id = useId();
  return <svg viewBox="0 0 216 77">
    <defs>
      <linearGradient id={`${id}-moon`} x2="0" y2="1">
        <stop stopColor="var(--sunlight)" />
        <stop offset=".3" stopColor="var(--moonlit)" />
        <stop offset="1" stopColor="var(--sky)" />
      </linearGradient>
      <linearGradient id={`${id}-edges`}>
        <stop />
        <stop offset=".2" stopColor="#fff" />
        <stop offset=".8" stopColor="#fff" />
        <stop offset="1" />
      </linearGradient>
      <radialGradient id={`${id}-sky`}>
        <stop stopColor="var(--moonlit)" stopOpacity=".8" />
        <stop offset=".4" stopColor="var(--sky)" stopOpacity=".4" />
        <stop offset=".7" stopColor="var(--accent)" stopOpacity=".1" />
        <stop offset="1" stopColor="var(--accent)" stopOpacity="0" />
      </radialGradient>
      <mask id={`${id}-landscape`}>
        <path fill={`url(#${id}-edges)`} d="M0 0h216v82H0z" />
      </mask>
    </defs>
    <ellipse cx="111" cy="40" fill={`url(#${id}-sky)`} rx="93" ry="40" />
    <g shapeRendering="crispEdges">
      <path fill="var(--starlight)" d="M70 14h1v1h-1zm36 11h1v1h-1z" opacity=".4" />
      <path fill="var(--starlight)" d="M162 6h1v1h-1z" opacity=".3" />
      <path fill="var(--starlight)" d="M125 15h1v1h-1z" opacity=".7" />
      <path fill="var(--starlight)" d="M141 31h1v1h-1z" opacity=".4" />
      <path fill="var(--starlight)" d="M178 23h1v1h-1z" opacity=".2" />
      <path fill="var(--starlight)" d="M113 35h1v1h-1z" opacity=".6" />
      <path fill="var(--starlight)" d="M129 22h1v1h-1z" opacity=".7" />
      <path fill="var(--starlight)" d="M159 24h1v1h-1z" opacity=".8" />
      <path fill="var(--starlight)" d="M151 18h1v1h-1z" opacity=".4" />
      <path fill="var(--starlight)" d="M150 19h1v1h-1z" opacity=".7" />
      <path fill="var(--starlight)" d="M93 37h1v1h-1z" opacity=".3" />
      <path fill="var(--starlight)" d="M91 14h1v1h-1z" opacity=".8" />
      <path fill="var(--starlight)" d="M171 42h1v1h-1z" opacity=".6" />
      <path fill="var(--starlight)" d="M185 16h1v1h-1z" opacity=".5" />
      <path fill="var(--starlight)" d="M109 28h1v1h-1z" opacity=".7" />
      <path fill="var(--starlight)" d="M72 8h1v1h-1z" opacity=".4" />
      <path fill="var(--starlight)" d="M56 13h1v1h-1z" opacity=".6" />
      <path fill="var(--starlight)" d="M139 28h1v1h-1z" opacity=".7" />
      <path fill="var(--starlight)" d="M77 17h1v1h-1z" opacity=".4" />
      <path fill="var(--starlight)" d="M52 39h1v1h-1z" opacity=".3" />
      <path fill="var(--starlight)" d="M65 11h1v1h-1zm41-7h1v1h-1z" opacity=".2" />
      <path fill="var(--starlight)" d="M30 6h1v1h-1z" opacity=".7" />
      <path fill="var(--starlight)" d="M26 42h1v1h-1z" opacity=".4" />
      <path fill="var(--starlight)" d="M167 37h1v1h-1z" opacity=".3" />
      <path fill="var(--starlight)" d="M77 10h1v1h-1z" opacity=".7" />
      <path fill="var(--starlight)" d="M53 20h1v1h-1z" opacity=".3" />
      <path fill="var(--starlight)" d="M56 36h1v1h-1z" opacity=".2" />
      <path fill="var(--starlight)" d="M78 34h1v1h-1z" opacity=".4" />
      <path fill="var(--starlight)" d="M170 28h1v1h-1z" opacity=".2" />
      <path fill="var(--starlight)" d="M160 40h1v1h-1z" opacity=".7" />
      <path fill="var(--starlight)" d="M190 18h1v1h-1z" opacity=".5" />
      <path fill="var(--starlight)" d="M60 27h1v1h-1z" opacity=".4" />
      <path fill="var(--starlight)" d="M121 8h1v1h-1z" opacity=".5" />
      <path fill="var(--starlight)" d="M38 11h1v1h-1z" opacity=".6" />
      <path fill="var(--starlight)" d="M90 8h1v1h-1z" opacity=".3" />
      <path fill="var(--starlight)" d="M104 23h1v1h-1z" opacity=".6" />
      <path fill="var(--starlight)" d="M73 29h1v1h-1zm26-12h1v1h-1z" opacity=".4" />
      <path fill="var(--starlight)" d="M67 21h1v1h-1z" opacity=".7" />
      <path fill="var(--starlight)" d="M92 41h1v1h-1z" opacity=".5" />
      <path fill="var(--starlight)" d="M155 32h1v1h-1z" opacity=".4" />
      <path fill="var(--starlight)" d="M152 15h1v1h-1z" opacity=".2" />
      <path fill="var(--starlight)" d="M50 36h1v1h-1z" opacity=".6" />
      <path fill="var(--starlight)" d="M180 22h1v1h-1z" opacity=".7" />
      <path fill="var(--starlight)" d="M138 5h1v1h-1z" opacity=".5" />
      <path fill="var(--starlight)" d="M67 18h1v1h-1z" opacity=".4" />
      <path fill="var(--starlight)" d="M124 42h1v1h-1zM25 7h1v1h-1zm85 22h1v1h-1z" opacity=".7" />
      <path fill="var(--starlight)" d="M178 14h1v1h-1z" opacity=".4" />
      <path fill="var(--starlight)" d="M94 37h1v1h-1z" opacity=".7" />
      <path fill="var(--starlight)" d="M49 31h1v1h-1zm106-11h1v1h-1z" opacity=".5" />
      <path fill="var(--starlight)" d="M170 41h1v1h-1z" opacity=".4" />
      <path fill="var(--starlight)" d="M106 12h1v1h-1z" opacity=".2" />
      <path fill="var(--starlight)" d="M103 36h1v1h-1zm-7-8h1v1h-1z" opacity=".7" />
      <path fill="var(--starlight)" d="M144 20h1v1h-1zM34 7h1v1h-1z" opacity=".4" />
      <path fill="var(--starlight)" d="M142 42h1v1h-1z" opacity=".6" />
      <path fill="var(--starlight)" d="M36 39h1v1h-1z" opacity=".3" />
      <path fill="var(--starlight)" d="M27 23h1v1h-1z" opacity=".5" />
      <path fill="var(--starlight)" d="M93 26h1v1h-1z" opacity=".2" />
      <path fill="var(--starlight)" d="M29 4h1v1h-1z" opacity=".7" />
      <path fill="var(--starlight)" d="M158 32h1v1h-1z" opacity=".8" />
      <path fill="var(--starlight)" d="M75 25h1v1h-1z" opacity=".6" />
      <path fill="var(--starlight)" d="M124 20h1v1h-1z" opacity=".5" />
      <path fill="var(--starlight)" d="M154 5h1v1h-1z" opacity=".4" />
      <path fill="var(--starlight)" d="M103 13h1v1h-1zm-26 0h1v1h-1z" opacity=".5" />
      <path fill="var(--starlight)" d="M101 28h1v1h-1z" opacity=".8" />
      <path fill="var(--starlight)" d="M62 37h1v1h-1z" opacity=".5" />
      <path fill="var(--starlight)" d="M166 17h1v1h-1z" opacity=".3" />
      <path fill="var(--starlight)" d="M88 32h1v1h-1zM59 4h1v1h-1z" opacity=".2" />
      <path fill="var(--starlight)" d="M56 40h1v1h-1z" opacity=".4" />
      <path fill="var(--starlight)" d="M169 36h1v1h-1z" opacity=".3" />
      <path fill="var(--starlight)" d="M45 25h1v1h-1z" opacity=".5" />
      <path fill="var(--sky)" d="M74 10h1v2h2v1h-2v2h-1v-2h-2v-1h2Z" />
      <path fill="var(--starlight)" d="M154 19h1v2h2v1h-2v2h-1v-2h-2v-1h2Z" />
      <path fill="var(--slope)" d="M49 28h1v2h2v1h-2v2h-1v-2h-2v-1h2Z" />
      <path fill={`url(#${id}-moon)`} d="M111 9h6v1h-6zm-5 1h16v1h-16zm-2 1h20v1h-20zm-2 1h24v1h-24zm-1 1h26v1h-26zm-2 1h30v1H99zm-1 1h32v1H98zm-1 1h34v1H97zm-1 1h36v1H96zm-1 1h38v1H95zm0 1h38v1H95zm-1 1h40v1H94zm0 1h40v1H94zm-1 1h42v1H93zm0 1h42v1H93zm-1 1h44v1H92zm0 1h44v1H92zm0 1h44v1H92zm-1 1h46v1H91zm0 1h46v1H91zm0 1h46v1H91zm0 1h46v1H91zm0 1h46v1H91zm0 1h46v1H91zm0 1h46v1H91zm0 1h46v1H91zm0 1h46v1H91zm0 1h46v1H91zm0 1h46v1H91zm1 1h44v1H92zm0 1h44v1H92zm0 1h44v1H92zm1 1h42v1H93zm0 1h42v1H93zm1 1h40v1H94zm0 1h40v1H94zm1 1h38v1H95zm0 1h38v1H95zm1 1h36v1H96zm1 1h34v1H97zm1 1h32v1H98zm1 1h30v1H99zm2 1h26v1h-26zm1 1h24v1h-24zm2 1h20v1h-20zm2 1h16v1h-16zm5 1h6v1h-6z" />
      <path fill="#fff" d="M103 17h3v1h-3zm7 21h2v1h-2zm22-3h2v1h-2zm-27-19h2v1h-2zm-1-1h1v1h-1zm-5 11h1v1h-1zm5 0h1v1h-1zm-4-7h3v1h-3zm22 0h3v1h-3zm-16 15h2v1h-2zm17-5h1v1h-1zm-10 7h1v1h-1zm-17-5h3v1h-3zm20 6h3v1h-3zm-13-19h1v1h-1zm28 19h3v1h-3zm-21 0h3v1h-3z" opacity=".2" />
      <path fill="#fff" d="M105 34h3v1h-3zm16-8h1v1h-1zm5-1h3v1h-3z" opacity=".2" />
      <path fill="var(--starlight)" d="M79 26h17v1H79zm-9 1h11v1H70zm68 5h18v1h-18zm-10 1h21v1h-21zM80 15h21v1H80zm4 1h15v1H84zm65 11h10v1h-10zM46 35h25v1H46zm108-1h14v1h-14zM36 39h26v1H36zm85-26h20v1h-20zm17 1h6v1h-6z" opacity=".5" />
      <g mask={`url(#${id}-landscape)`}>
        <path fill="var(--ridge)" d="M0 68V58h1v-2h2v1h1v-1h1v-1h3v-1h1v-1h1v1h1v-1h1v-1h4v-1h2v-1h1v1h2v-1h1v-1h2v-1h1v2h1v-2h2v1h1v-1h1v-1h2v-1h1v-1h1v1h1v-1h3v-2h2v-1h1v1h1v-1h2v-1h2v1h1v1h3v1h1v1h1v1h1v-2h2v-2h2v-2h1v-1h2v-1h1v-2h2v-1h2v-1h1v-1h2v1h1v1h1v1h1v1h2v1h2v2h2v-1h1v1h1v-1h2v-1h4v-1h1v1h1v-1h3v-2h1v1h1v1h2v1h1v1h3v1h2v1h2v1h2v1h3v2h2v-1h5v-1h2v-1h1v1h1v-1h1v-1h1v1h1v-1h3v-1h1v1h1v-1h2v-1h2v-1h1v1h2v-1h2v1h1v1h1v-1h1v1h1v-1h1v1h1v1h2v1h1v1h3v-1h1v-1h2v-1h2v-1h1v-2h1v1h1v-2h1v1h1v-1h1v-2h2v-1h2v-1h3v-1h1v-2h1v2h3v2h2v1h1v1h1v1h1v-1h1v-1h4v-1h1v-1h2v2h2v2h1v1h2v1h1v1h1v3h2v2h1v1h1v1h1v1h2v1h3v1h1v1h3v1h1v1h1v-1h1v1h1v1h2v1h3v1h1v1h1v-1h1v13Z" />
        <path fill="var(--starlight)" d="m151 43 15-13-4 7-2-1-2 3h-2z" opacity=".5" />
        <path fill="var(--starlight)" d="m54 44 12-11-5 8-2-1z" opacity=".6" />
        <path fill="var(--trees)" d="M0 68v-8h2v-2h3v-1h1v1h2v-2h2v-1h2v-1h1v-1h1v1h1v-1h2v-1h2v-1h2v-1h1v-1h3v-1h1v-2h1v1h1v-2h1v-1h1v2h1v-1h1v2h4v2h1v-1h1v1h1v1h1v-1h1v2h4v-1h1v-1h1v1h1v-1h1v1h1v-2h1v1h1v-1h2v-1h1v-1h1v1h2v-1h1v1h2v1h4v1h2v1h5v2h1v-1h1v1h1v1h2v-1h1v2h3v1h2v1h1v-2h1v1h1v-1h4v1h1v-1h3v1h1v-1h2v1h1v-2h2v1h2v-1h3v1h1v-2h2v1h2v-1h1v1h2v-1h2v1h1v-1h4v-1h2v1h2v-1h3v-1h1v1h1v1h1v-2h1v1h1v-1h1v1h2v-1h2v1h1v-1h1v-1h5v-1h5v-1h1v1h1v-2h4v-1h1v1h1v-2h1v1h1v-1h1v1h1v-2h3v-1h2v-1h1v1h2v1h1v1h1v-1h2v1h1v1h3v1h1v-1h1v2h1v-1h2v1h2v1h3v-1h1v-1h1v-1h1v1h1v-2h1v-1h1v1h2v-1h1v-2h1v1h1v-1h2v-2h1v2h1v-1h1v2h3v1h1v1h1v1h2v1h1v-1h1v2h3v1h1v20Z" />
        <path fill="var(--forest)" d="M0 68v-8h2v-1h2v-1h1v1h1v-2h5v-1h1v-1h1v1h3v-1h1v-1h1v-1h1v1h1v-1h4v-1h4v1h7v2h1v-1h1v1h2v-1h1v2h1v-1h1v1h1v1h1v-2h1v1h1v-1h6v-1h6v-1h1v-1h1v1h3v2h2v1h3v-1h1v1h1v1h2v1h1v1h4v2h7v-1h1v1h1v-1h1v1h3v-1h2v1h1v-1h1v1h1v-2h1v2h2v-1h1v-1h1v1h1v1h1v-2h2v1h3v-1h1v2h1v-1h3v-1h3v1h1v-1h2v1h2v-1h2v-1h1v1h1v1h1v-1h1v1h1v-1h2v-1h1v1h1v1h1v-1h1v-1h2v1h2v-1h1v1h1v-1h2v-1h1v1h1v-2h1v1h2v-1h2v-1h2v-1h2v1h2v-1h2v-1h1v1h2v-2h5v-1h4v1h1v-1h1v2h1v-1h1v1h1v1h2v-2h1v2h2v-1h1v1h1v1h2v1h4v1h1v-1h1v2h1v-1h2v-1h2v1h1v-1h2v1h1v-1h2v-1h1v1h3v1h1v-2h2v1h3v-1h3v-1h1v2h2v-1h1v13Z" />
        <path fill="var(--shadow)" d="M0 69v-8h1v-2h1v1h1v1h2v-2h1v1h4v-1h2v1h1v-1h6v1h1v-1h1v-1h3v1h4v1h1v-1h2v1h1v-1h1v1h1v-1h1v1h1v-1h1v1h2v1h1v-1h1v1h1v-1h1v1h2v1h1v-1h1v1h1v-1h3v2h1v-1h1v1h2v-1h1v1h2v-1h1v1h2v-2h1v1h1v-1h2v-1h1v1h1v-1h1v1h5v-1h1v-1h2v1h1v-1h2v1h1v-1h1v1h1v1h3v1h1v1h1v-1h2v1h1v1h4v1h2v1h1v-1h1v1h2v1h1v-1h1v-1h2v1h1v-1h1v1h4v-1h1v1h1v-2h1v2h3v-1h1v1h1v-1h2v-1h4v1h6v-1h1v1h1v-1h1v1h1v-1h1v1h1v-2h1v2h2v-1h3v1h1v-1h2v-1h2v1h1v-1h2v1h1v-2h3v1h2v-2h2v1h3v-1h2v-1h2v-1h1v2h1v-1h1v-1h1v1h1v-1h3v-1h1v1h2v-1h2v-1h2v1h1v-1h3v-1h1v1h2v-2h3v1h1v-1h4v-1h1v1h2v-1h1v-1h1v1h2v2h4v1h1v1h1v-2h1v1h2v1h2v1h3v10Z" />
        <path fill="var(--silhouette)" d="M29 35h1v30h-1z" />
        <path fill="var(--silhouette)" d="m29 37-2 5h5zm0 6-3 5h7zm0 6-4 5h9zm0 6-5 5h11zm-6-12h1v21h-1z" />
        <path fill="var(--silhouette)" d="m23 43-2 5h5z" />
        <path fill="var(--silhouette)" d="m23 47-3 5h7zm0 5-3 5h7z" />
        <path fill="var(--silhouette)" d="m23 56-4 5h9zm21-8h1v18h-1z" />
        <path fill="var(--silhouette)" d="m44 48-2 5h5z" />
        <path fill="var(--silhouette)" d="m44 51-2 5h5z" />
        <path fill="var(--silhouette)" d="m44 55-3 5h7z" />
        <path fill="var(--silhouette)" d="m44 58-4 5h9zm11-11h1v21h-1z" />
        <path fill="var(--silhouette)" d="m55 47-2 5h5z" />
        <path fill="var(--silhouette)" d="m55 51-3 5h7zm0 5-3 5h7z" />
        <path fill="var(--silhouette)" d="m55 60-4 5h9zm116-17h1v22h-1z" />
        <path fill="var(--silhouette)" d="m171 43-2 5h5zm0 5-3 5h7z" />
        <path fill="var(--silhouette)" d="m171 52-3 5h7zm0 5-4 5h9zm7-25h1v33h-1z" />
        <path fill="var(--silhouette)" d="m178 35-2 5h5zm0 6-3 5h7zm0 7-5 5h11zm0 6-6 5h13zm8-11h1v22h-1z" />
        <path fill="var(--silhouette)" d="m186 43-2 5h5zm0 5-3 5h7z" />
        <path fill="var(--silhouette)" d="m186 52-3 5h7zm0 5-4 5h9zm11-23h1v31h-1z" />
        <path fill="var(--silhouette)" d="m197 36-2 5h5zm0 6-3 5h7zm0 7-4 5h9zm0 6-6 5h13zM72 52h1v16h-1z" />
        <path fill="var(--silhouette)" d="m72 51-2 5h5z" />
        <path fill="var(--silhouette)" d="m72 54-2 5h5z" />
        <path fill="var(--silhouette)" d="m72 58-3 5h7z" />
        <path fill="var(--silhouette)" d="m72 61-3 5h7zM12 40h1v26h-1z" />
        <path fill="var(--silhouette)" d="m12 41-2 5h5zm0 5-3 5h7zm0 6-4 5h9zm0 5-5 5h11z" />
        <path fill="var(--silhouette)" d="m0 56 16 1 20 4 19 4 24-6 5-1 4-3h26l3 2h11l7 4 17 2 18-3 17 1 12-5 17 3v17H0z" />
        <path fill="var(--bg-app)" d="m0 62 34 4 25 3 14-4 11 1 22-1 13-1 16 1 33 1 25-3h23v15H0z" />
        <path fill="var(--bg-app)" d="M128 64h2v1h-2z" opacity=".2" />
        <path fill="var(--sky)" d="M91 67h5v1h-5z" opacity=".2" />
        <path fill="var(--bg-app)" d="M58 64h4v1h-4z" opacity=".3" />
        <path fill="var(--sky)" d="M133 63h3v1h-3z" opacity=".3" />
        <path fill="var(--bg-app)" d="M60 65h5v1h-5z" opacity=".2" />
        <path fill="var(--sky)" d="M97 65h4v1h-4z" opacity=".2" />
        <path fill="var(--sky)" d="M69 65h3v1h-3z" opacity=".3" />
        <path fill="var(--sky)" d="M114 61h1v1h-1zm-95 5h3v1h-3z" opacity=".2" />
        <path fill="var(--bg-app)" d="M43 60h3v1h-3z" opacity=".3" />
        <path fill="var(--sky)" d="M57 62h5v1h-5zm51 1h3v1h-3zm-74 5h4v1h-4zm97-1h2v1h-2zm15-1h4v1h-4zm23-5h3v1h-3zm-76 1h2v1h-2z" opacity=".2" />
        <path fill="var(--bg-app)" d="M113 67h3v1h-3z" opacity=".3" />
        <path fill="var(--bg-app)" d="M155 66h2v1h-2z" opacity=".2" />
        <path fill="var(--sky)" d="M56 69h5v1h-5z" opacity=".2" />
        <path fill="var(--bg-app)" d="M52 69h4v1h-4z" opacity=".2" />
        <path fill="var(--sky)" d="M71 63h3v1h-3zm70 4h1v1h-1z" opacity=".3" />
        <path fill="var(--sky)" d="M74 62h3v1h-3zm-19 3h1v1h-1z" opacity=".2" />
        <path fill="var(--sky)" d="M121 62h4v1h-4z" opacity=".3" />
        <path fill="var(--bg-app)" d="M31 62h4v1h-4z" opacity=".3" />
        <path fill="var(--sky)" d="M107 62h2v1h-2zm-19 4h2v1h-2zm-36-5h1v1h-1z" opacity=".2" />
        <path fill="var(--bg-app)" d="M167 69h5v1h-5zM64 61h2v1h-2zm106 0h2v1h-2z" opacity=".2" />
        <path fill="var(--sky)" d="M124 62h2v1h-2z" opacity=".2" />
        <path fill="var(--bg-app)" d="M67 60h5v1h-5zm40 8h4v1h-4z" opacity=".2" />
        <path fill="var(--sky)" d="M89 65h2v1h-2z" opacity=".2" />
        <path fill="var(--bg-app)" d="M65 60h1v1h-1zm75 0h5v1h-5z" opacity=".2" />
        <path fill="var(--sky)" d="M57 64h4v1h-4zm36-2h5v1h-5zm-43 6h2v1h-2z" opacity=".2" />
        <path fill="var(--bg-app)" d="M27 67h2v1h-2zm127-2h4v1h-4z" opacity=".2" />
        <path fill="var(--sky)" d="M111 69h1v1h-1z" opacity=".2" />
        <path fill="var(--sky)" d="M83 64h4v1h-4z" opacity=".3" />
        <path fill="var(--bg-app)" d="M169 68h5v1h-5z" opacity=".3" />
        <path fill="var(--sky)" d="M18 64h4v1h-4zm44 5h1v1h-1zm-3-8h5v1h-5z" opacity=".2" />
        <path fill="var(--bg-app)" d="M184 62h4v1h-4z" opacity=".2" />
        <path fill="var(--sky)" d="M173 68h4v1h-4zm-4 1h1v1h-1zM31 61h4v1h-4z" opacity=".2" />
        <path fill="var(--bg-app)" d="M30 68h2v1h-2z" opacity=".2" />
        <path fill="var(--sky)" d="M78 66h1v1h-1z" opacity=".2" />
        <path fill="var(--bg-app)" d="M194 68h5v1h-5z" opacity=".3" />
        <path fill="var(--bg-app)" d="M29 69h2v1h-2z" opacity=".2" />
        <path fill="var(--bg-app)" d="M111 63h5v1h-5z" opacity=".3" />
        <path fill="var(--sky)" d="M125 68h1v1h-1z" opacity=".2" />
        <path fill="var(--bg-app)" d="M140 69h3v1h-3zm-26-6h3v1h-3z" opacity=".2" />
        <path fill="var(--sky)" d="M18 62h3v1h-3z" opacity=".2" />
        <path fill="var(--sky)" d="M32 67h1v1h-1zm162-4h3v1h-3z" opacity=".3" />
        <path fill="var(--bg-app)" d="M109 65h3v1h-3z" opacity=".2" />
        <path fill="var(--trees)" d="m82 60 6-4h19l4 1h7l-5 1h-12l-3 1h-8z" />
      </g>
      <path fill="var(--silhouette)" d="m45 32 7 3 9 1 8-1 10-3 10-4 8-2h5l3-2h4l3-3 3-1 2-2h7l3 2h6l3 2h4l2 2v5h-6l-2-1h-6l-2-1-3 1 5 3 8 1 5-1-2 3-8 1-7-2-3-1-2 3-4 3-4 1-4 3-9 2H88l-5-3-5-2-8 1h-9l-6-1-6-3z" />
      <path fill="var(--forest)" d="m98 38 9 2 2 4 5 3-2 7 6 1 1 2h-11v-7l-8-2-4-4z" />
      <path fill="var(--silhouette)" d="m86 36 8-4 5 3-1 6-4 4-4 2-6 4v3l7 1v2H79v-7l7-6-2-4zm24 1 3 1-1 4 4-2 2 1-2 1 2 1h-2l-5 1-2-1z" />
      <path fill="var(--silhouette)" d="m116 36 3 3 4-1 1 2-2-1-2 2h-4l-2-3zm9-8 1 2 1-2zm3 0 1 2 1-2zm3 0 1 2 1-2zm3 0 1 2 1-2zm3 1 1 2 1-2zm3 0 1 2 1-2z" />
      <path fill="var(--rim)" d="m50 35 9 1 11-1 10-4 11-4 8-2h4l3-2h4l4-3 3-3h7l4 2h5l3 2h4l2 2h-2l-4-1-4-1h-4l-5-2h-6l-3 3-4 2-10 4h-7l-7 3-9 3-6 2-11 1z" />
      <path fill="var(--trees)" d="m83 39 4-5 7-2 4 3-6-1-5 2-3 4zm21-5 9-8 6-2-5 3-2 4z" />
      <path fill="var(--sunlight)" d="M122 22h3v1h-3z" />
      <path fill="var(--sky)" d="M123 23h1v1h-1z" />
      <path fill="var(--slope)" d="M138 24h1v1h-1z" />
      <path fill="var(--trees)" d="M127 32h7v1h-7z" />
      <path fill="var(--trees)" d="M97 31h1v1h-1zm3-3h1v1h-1zm-1 2h1v1h-1zm3 1h1v1h-1zm4-2h1v1h-1zm-12 1h1v1h-1zm1 0h1v1h-1zm8-1h1v1h-1zm-13 0h1v1h-1zm1 1h1v1h-1z" opacity=".8" />
      <path fill="var(--moonlit)" d="M39 59h1v1h-1zm25-1h1v1h-1zm54 5h1v1h-1zm29-4h1v1h-1zm10-9h1v1h-1zm21 1h1v1h-1zM72 49h1v1h-1zm-9-3h1v1h-1zm86 8h1v1h-1zM27 53h1v1h-1z" />
    </g>
  </svg>;
});
