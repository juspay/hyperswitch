// Helpers for tokenized connector webhook URLs, shaped as
// `/webhooks/token/{token}/{connector_name}/{merchant_id}/{connector_id}`.
//
// A tokenized URL is a bearer credential. Never pass one to Chai as an
// assertion subject: Chai renders the subject into the Cypress command log and
// into failure messages, which puts the token there regardless of `log: false`
// on the request that carried it. Assert on the booleans these helpers return,
// with a non-secret label.

export const TOKENIZED_URL = /\/webhooks\/token\/([^/]+)\/[^/]+\/[^/]+\/[^/]+$/;

export const isTokenized = (url) => TOKENIZED_URL.test(url);

export const tokenOf = (url) => TOKENIZED_URL.exec(url)[1];

// The same URL carrying a different token, for negative authentication tests.
export const withToken = (url, token) => url.replace(tokenOf(url), token);

// Mirrors `MaskedWebhookUrl::new` (api_models::admin): every occurrence of the
// token is replaced by its first `MASKED_TOKEN_VISIBLE_CHARS` characters and
// `****`. Rebuilding the expected string exactly is what makes the one-time
// reveal contract testable -- a `contain("****")` check would also pass on a
// URL that masked the head of the token and then leaked the rest.
const MASKED_TOKEN_VISIBLE_CHARS = 4;

export const maskedUrl = (url) => {
  const token = tokenOf(url);
  return url.replaceAll(
    token,
    `${token.slice(0, MASKED_TOKEN_VISIBLE_CHARS)}****`
  );
};
