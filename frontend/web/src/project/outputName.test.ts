import {describe,expect,it} from 'vitest';
import {outputName} from './outputName';
const info={product_number:'AIR/2210',revision:'M9 EVT11B',stage:'EVT',description:'',author:'',organization:'',tags:[],archived:false,thumbnail:''};
describe('manufacturing download names',()=>{
 it('preserves old names without explicit product data',()=>expect(outputName('original','Title')).toBe('original'));
 it('uses file-safe product and revision',()=>expect(outputName('original','Title',info)).toBe('AIR-2210-M9-EVT11B'));
 it('uses the title when only a revision exists',()=>expect(outputName('original','基板', {...info,product_number:''})).toBe('基板-M9-EVT11B'));
});
