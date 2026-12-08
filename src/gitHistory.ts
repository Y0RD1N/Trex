export type GitCommit = {
  sha: string;
  parents: string[];
  author: string;
  date: string;
  subject: string;
  refs: { name: string; kind: "head" | "local" | "remote" }[];
};

export type GitHistory = { commits: GitCommit[]; hasMore: boolean };
export const HISTORY_PAGE = 100;
export const HISTORY_LIMIT = 2000;
export const HISTORY_ROW_HEIGHT = 55;

export function layoutGitHistory(commits: GitCommit[]) {
  const positions = new Map(commits.map((commit, index) => [commit.sha, index]));
  const pending = new Map<string, number>();
  const occupied = new Set<number>();
  let laneCount = 0;
  const reserve = (sha: string) => {
    let lane = 0;
    while (occupied.has(lane)) lane++;
    occupied.add(lane);
    pending.set(sha, lane);
    laneCount = Math.max(laneCount, lane + 1);
    return lane;
  };
  const nodes = commits.map((commit, index) => {
    const lane = pending.get(commit.sha) ?? reserve(commit.sha);
    pending.delete(commit.sha);
    occupied.delete(lane);
    const edges = commit.parents.map((sha, parentIndex) => {
      const to = positions.get(sha) ?? commits.length;
      let target = pending.get(sha);
      if (target === undefined && parentIndex === 0) {
        target = lane;
        pending.set(sha, lane);
        occupied.add(lane);
      }
      target ??= reserve(sha);
      return { sha, from: index, to, startLane: lane, endLane: target };
    });
    return { lane, edges };
  });
  return { nodes, laneCount, positions };
}
