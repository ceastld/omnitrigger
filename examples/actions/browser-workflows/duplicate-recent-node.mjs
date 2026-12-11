import {runDuplicateRecent} from './duplicate-recent.mjs';
/** @param {Pick<import('./sdk/api').ActionContext,'input'|'browser'|'signal'>} ctx */
export default ctx=>runDuplicateRecent(ctx);
