import { lineageFileExists, lineageSample } from '@/lib/recordings';
import { basePath } from '@/lib/shared';

/**
 * The real lineage viewer, embedded unchanged (design S8): one offline HTML file in a sandboxed frame with scripts only,
 * so it cannot reach this page's origin. With scripts off in the frame it is still a complete static document.
 * `src` is a path under public/ such as `lineage/sample.html`; without one the generated sample is used.
 */
export function LineageFrame({ src, title, command }: { src?: string; title?: string; command?: string }) {
  const rel = src ?? lineageSample();
  const label = title ?? 'Lineage of a struck claim (sample from a recorded run)';
  if (!rel || !lineageFileExists(rel)) {
    return (
      <p className="wx-note" role="note">
        The generated lineage sample is not part of this build yet. It is written by <code>examples/record.py</code> into{' '}
        <code>public/lineage/</code> from a recorded run; until then this page describes the viewer in words only.
      </p>
    );
  }
  const url = `${basePath}/${rel}`;
  return (
    <figure className="wx-lineage not-prose">
      <iframe src={url} title={label} sandbox="allow-scripts" loading="lazy" />
      <figcaption>
        <a href={url}>Open the viewer full page</a>
        {command && (
          <>
            {' '}
            · made by <code>{command}</code>
          </>
        )}
        <span className="wx-sub"> · one offline file, sandboxed here, no network</span>
      </figcaption>
    </figure>
  );
}
