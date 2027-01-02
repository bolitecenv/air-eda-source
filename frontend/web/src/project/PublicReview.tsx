import {createContext,useContext} from 'react';

export interface PublicReview {
  net: string | null;
  selectNet: (net: string | null) => void;
  focus: {moduleId:string; componentId?:string; partId?:string; nonce:number} | null;
}
export const PublicReviewContext=createContext<PublicReview|null>(null);
export const usePublicReview=()=>useContext(PublicReviewContext);
