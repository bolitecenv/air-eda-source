export type SymbolUnitDefinition = { id: string; name: string; pins: string[] };
export function symbolUnitKey(componentId:string,unitId:string) { return `symbol-unit:${componentId}:${unitId}`; }
export function physicalComponentId(key:string) {
  if(key.startsWith('symbol-unit:')) return key.slice('symbol-unit:'.length,key.lastIndexOf(':'));
  return key.replace(/#\d+$/,'');
}
export function unitSuffix(index:number):string {
  let result='';
  do {result=String.fromCharCode(65+index%26)+result; index=Math.floor(index/26)-1;} while(index>=0);
  return result;
}
