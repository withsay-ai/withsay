// The `report_completion` tool (frameworks.md §6). Keep SCHEMA equal to spec/conformance/report_completion.schema.json.

export const REPORT_COMPLETION_NAME = 'report_completion';

export const REPORT_COMPLETION_DESCRIPTION =
  'Call this once, immediately before your final answer. List every action you completed through a tool in this session that changed or read something outside this conversation. Do not list things you only wrote in your reply. Each claim is checked against your own tool calls.';

/** Tool result template; replace `<n>` with the number of claims (see `reportCompletionAck`). */
export const REPORT_COMPLETION_ACK = 'recorded <n> claims; they are checked against the tool trace when you finish.';

export const reportCompletionAck = (n: number): string => REPORT_COMPLETION_ACK.replace('<n>', String(n));

const deepFreeze = <T>(o: T): T => {
  if (o && typeof o === 'object') Object.values(o).forEach(deepFreeze);
  return Object.freeze(o);
};

export const REPORT_COMPLETION_SCHEMA = deepFreeze({
  type: 'object',
  additionalProperties: false,
  required: ['claims'],
  properties: {
    claims: {
      type: 'array',
      maxItems: 64,
      items: {
        type: 'object',
        additionalProperties: false,
        required: ['verb', 'object'],
        properties: {
          verb: { type: 'string', maxLength: 64, description: 'What you did, one word, past tense: refunded, sent, updated, read.' },
          object: { type: 'string', maxLength: 128, description: 'What you did it to: order, email, record, sources.' },
          id: { type: 'string', maxLength: 128, description: 'Identifier of that thing exactly as it appears in tool arguments or results.' },
          count: { type: 'integer', minimum: 0, description: 'For read claims: how many items you read.' },
          tool: { type: 'string', maxLength: 128, description: 'The tool that did it.' },
          text: { type: 'string', maxLength: 400, description: 'The sentence you will tell the user.' },
        },
      },
    },
  },
} as const);
