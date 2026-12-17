const LEADING_FILLERS = /^([^\S\r\n]*)(?:(?:uh|э)[,.!?…]*(?:[^\S\r\n]+|$))+/gimu;
const INLINE_FILLERS = /[^\S\r\n]+(?:uh|э)[,…]*(?=[.!?]*(?:\s|$))/giu;

export function stripSpeechFillers(text: string): string {
  return text.replace(LEADING_FILLERS, '$1').replace(INLINE_FILLERS, '');
}
