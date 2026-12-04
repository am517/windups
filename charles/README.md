# Charles

Charles is the download windup. Search is built; downloads are not.

## Search

`charles search [--config PATH] [--dry-run] QUERY...`

Default: if `[search] searxng_url` is a local (loopback) SearXNG and it answers, query it and print results. Otherwise open the user's own browser. A remote SearXNG URL is not contacted. SearXNG should be installed natively or with Homebrew, not with Docker.

`--dry-run` only says which route would be used. It does not open the browser and does not send the query.

If `[search] browser_search_url` is empty, Charles opens the browser without choosing a search engine and prints the query.
