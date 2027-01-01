/**
 * El espacio «General»: chats que no pertenecen a ningún proyecto (limpiar el equipo, una duda suelta…).
 *
 * Por dentro es una entrada más de `config.projects`, para que chats, memoria, voz y móvil funcionen igual
 * que en un proyecto. Se añade al cargar y se quita al guardar: la configuración en disco no la contiene,
 * así que los demás agentes no la ven como proyecto y una versión anterior de trex la ignora. Las listas
 * que enseñan los proyectos de la persona usan `userProjects`.
 */
import type { AppConfig, Project } from "./types";

/** Debe ser el mismo que `general::ID` en `crates/trex-core/src/general.rs`. */
export const GENERAL_ID = "trex-general";
export const GENERAL_NAME = "General";
/** Lo que acompaña al nombre donde un proyecto enseñaría su ruta. */
export const GENERAL_HINT = "General · fuera de tus proyectos";

export const isGeneral = (projectId: string | null | undefined): boolean => projectId === GENERAL_ID;

export const userProjects = (projects: readonly Project[]): Project[] => projects.filter(project => !isGeneral(project.id));

/** `path` null (no se pudo preparar su carpeta): la app funciona igual, sin General. */
export function withGeneral(config: AppConfig, path: string | null): AppConfig {
  const projects = userProjects(config.projects);
  if (path) projects.push({ id: GENERAL_ID, name: GENERAL_NAME, path, color: null, favorite: false, createdAt: 0, lastOpenedAt: null });
  return { ...config, projects };
}

export const withoutGeneral = (config: AppConfig): AppConfig => ({ ...config, projects: userProjects(config.projects) });

/**
 * El proyecto al que ir cuando el activo ya no está. General no se elige solo: sin proyectos se ve la
 * bienvenida, salvo que General tenga chats abiertos.
 */
export function landingProject(projects: readonly Project[], tabs: readonly { projectId: string }[] = []): string | null {
  return userProjects(projects)[0]?.id
    ?? (projects.some(project => isGeneral(project.id)) && tabs.some(tab => isGeneral(tab.projectId)) ? GENERAL_ID : null);
}
