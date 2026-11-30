import type { Commit } from '../../services/tauri/types';

type Lane = { hash: string; color: number };

interface Edge {
  from: number;
  to: number;
  color: number;
  section: 'incoming' | 'outgoing' | 'through';
}

export interface GraphRow {
  column: number;
  color: number;
  edges: Edge[];
}

export function buildCommitGraph(commits: Commit[]) {
  const visible = new Set(commits.map((commit) => commit.hash));
  const lanes: Lane[] = [];
  let nextColor = 0;
  let columns = 1;
  const rows: GraphRow[] = [];

  for (const commit of commits) {
    const before = [...lanes];
    const incoming = before.findIndex((lane) => lane.hash === commit.hash);
    const column = incoming < 0 ? before.length : incoming;
    const color = incoming < 0 ? nextColor++ : before[incoming].color;
    const edges: Edge[] = [];
    if (incoming >= 0) {
      edges.push({ from: column, to: column, color, section: 'incoming' });
      lanes.splice(column, 1);
    }

    let insertAt = column;
    commit.parents.forEach((parent, index) => {
      if (!visible.has(parent)) return;
      if (!lanes.some((lane) => lane.hash === parent)) {
        lanes.splice(insertAt++, 0, { hash: parent, color: index === 0 ? color : nextColor++ });
      }
    });

    const positions = new Map(lanes.map((lane, index) => [lane.hash, index]));
    before.forEach((lane, from) => {
      const to = positions.get(lane.hash);
      if (lane.hash !== commit.hash && to !== undefined) edges.push({ from, to, color: lane.color, section: 'through' });
    });
    for (const parent of new Set(commit.parents)) {
      const to = positions.get(parent);
      if (to !== undefined) edges.push({ from: column, to, color: lanes[to].color, section: 'outgoing' });
    }
    columns = Math.max(columns, column + 1, lanes.length);
    rows.push({ column, color, edges });
  }

  return { rows, columns };
}

export const graphColumn = (index: number) => 11 + index * 13;
export const graphWidth = (columns: number) => graphColumn(columns - 1) + 11;

export function graphPath(edge: Edge) {
  const from = graphColumn(edge.from);
  const to = graphColumn(edge.to);
  const start = edge.section === 'outgoing' ? 50 : 0;
  const end = edge.section === 'incoming' ? 50 : 100;
  const middle = (start + end) / 2;
  return `M ${from} ${start} C ${from} ${middle}, ${to} ${middle}, ${to} ${end}`;
}
