import Markdown from 'react-markdown'
import remarkGfm from 'remark-gfm'

/** Read-only rich text; never load images, HTML, links or executable documents. */
export function AssistantMarkdown({ children }: { children: string }) {
  return <Markdown remarkPlugins={[remarkGfm]} skipHtml allowedElements={['p','strong','em','del','ul','ol','li','pre','code','blockquote','br','hr','h1','h2','h3','table','thead','tbody','tr','th','td']} unwrapDisallowed>{children}</Markdown>
}
