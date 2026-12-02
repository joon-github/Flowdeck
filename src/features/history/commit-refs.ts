export interface CommitRefs {
  head: boolean
  branches: string[]
  remoteBranches: string[]
  tags: string[]
}

/** Splits `git log %D` decorations into local branches, remote branches and tags. */
export function parseRefs(refs: string[], remotes: string[]): CommitRefs {
  const parsed: CommitRefs = { head: false, branches: [], remoteBranches: [], tags: [] }
  for (const ref of refs) {
    if (ref === 'HEAD') parsed.head = true
    else if (ref.startsWith('HEAD -> ')) {
      parsed.head = true
      parsed.branches.push(ref.slice(8))
    } else if (ref.startsWith('tag: ')) parsed.tags.push(ref.slice(5))
    else if (remotes.some((remote) => ref.startsWith(`${remote}/`))) {
      if (!ref.endsWith('/HEAD')) parsed.remoteBranches.push(ref)
    } else parsed.branches.push(ref)
  }
  return parsed
}

export const protectedBranches = ['main', 'master']

/** The branch name on the remote side of an upstream such as `origin/feature/x`. */
export function upstreamBranch(upstream: string | null | undefined, remotes: string[]) {
  if (!upstream) return null
  const remote = remotes.filter((name) => upstream.startsWith(`${name}/`)).sort((a, b) => b.length - a.length)[0]
  return remote ? upstream.slice(remote.length + 1) : upstream.slice(upstream.indexOf('/') + 1)
}
