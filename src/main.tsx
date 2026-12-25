/**
 * Punto de entrada del frontend de trex.
 *
 * Las tipografías (Inter para la interfaz, JetBrains Mono para el terminal y
 * los textos monoespaciados) se importan antes que el CSS para que los tokens
 * de `styles.css` encuentren las familias cargadas.
 *
 * Sin StrictMode a propósito: en desarrollo React monta los efectos dos veces
 * y eso volvería a crear los terminales xterm y a lanzar procesos PTY
 * duplicados.
 */
import ReactDOM from "react-dom/client";
import "@fontsource-variable/ibm-plex-sans";
import "@fontsource/ibm-plex-mono/400.css";
import "@fontsource/ibm-plex-mono/500.css";
import "@fontsource/ibm-plex-mono/600.css";
import "@fontsource-variable/jetbrains-mono";
import "@xterm/xterm/css/xterm.css";
import "./styles.css";
// Transparencias (Mica y cristal): reglas aparte, activas solo con su atributo.
import "./glass.css";
import App from "./App";
import ErrorBoundary from "./components/ErrorBoundary";
import { IS_MAC, IS_WINDOWS } from "./platform";
import { installActivityMotion } from "./activityMotion";
import { installInterfaceZoom } from "./interfaceZoom";
import { installScrollbars } from "./scrollbars";

// Windows 11 y macOS redondean la ventana y le ponen su borde y su sombra: el CSS
// no repite el marco (ver `--window-radius` en tokens.css). Antes del primer
// pintado, para que tampoco la pantalla de carga muestre esquinas de más.
if (IS_WINDOWS) document.documentElement.dataset.platform = "windows";
else if (IS_MAC) document.documentElement.dataset.platform = "macos";
// Los indicadores de actividad comparten reloj (menos fotogramas mientras el agente trabaja).
installActivityMotion();
installInterfaceZoom();
const removeScrollbars = installScrollbars();
if (import.meta.hot) import.meta.hot.dispose(removeScrollbars);

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(<ErrorBoundary scope="app"><App /></ErrorBoundary>);
