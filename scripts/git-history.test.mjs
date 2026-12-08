import assert from 'node:assert/strict';
import test from 'node:test';
import { load } from './ts-loader.mjs';

const { layoutGitHistory } = await load('gitHistory');
const commit = (sha, parents = [], refs = []) => ({ sha, parents, refs });

test('git history draws the diverging and converging edges of a merge', () => {
  const commits = [
    commit('merge', ['main', 'feature']),
    commit('feature', ['root'], [{ name: 'origin/feature', kind: 'remote' }]),
    commit('main', ['root']),
    commit('root'),
  ];
  const { nodes, laneCount, positions } = layoutGitHistory(commits);
  assert.equal(laneCount, 2);
  assert.deepEqual(nodes.map(node => node.lane), [0, 1, 0, 1]);
  assert.deepEqual(nodes[0].edges, [
    { sha: 'main', from: 0, to: 2, startLane: 0, endLane: 0 },
    { sha: 'feature', from: 0, to: 1, startLane: 0, endLane: 1 },
  ]);
  assert.equal(nodes[2].edges[0].endLane, nodes[3].lane);
  assert.equal(positions.get('feature'), 1);
  assert.deepEqual(commits[1].refs, [{ name: 'origin/feature', kind: 'remote' }]);
});

test('git history keeps a lane for parents beyond the loaded rows', () => {
  const { nodes } = layoutGitHistory([
    commit('left', ['outside']),
    commit('right', ['outside']),
  ]);
  assert.equal(nodes[0].edges[0].to, 2);
  assert.equal(nodes[1].edges[0].endLane, nodes[0].edges[0].endLane);
  assert.notEqual(nodes[1].lane, nodes[0].lane);
});
