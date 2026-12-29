import {mkdirSync,readFileSync,writeFileSync,renameSync} from 'node:fs';
import path from 'node:path';
import {panelKey} from '../src/grafana-panels.mjs';
import {HttpError} from './errors.mjs';

// A fixture set can show only some of the Grafana panels from Settings on
// Performance. fixture-panels.json holds the chosen panel keys; no file means all.
const file=directory=>path.join(directory,'fixture-panels.json');

/** Checks the panels chosen with the fixtures; null means every configured panel. */
export function prepareFixturePanels(input,configured=[]){
  if(input==null)return null;
  if(!Array.isArray(input)||input.length>20||input.some(key=>typeof key!=='string'))throw new HttpError(400,'Choose Grafana panels from the list in Settings');
  const known=new Set(configured.map(panelKey)),chosen=[...new Set(input)];
  if(chosen.some(key=>!known.has(key)))throw new HttpError(400,'A chosen Grafana panel is no longer in Settings. Reload and choose again');
  return chosen;
}
export function saveFixturePanels(directory,panels){
  mkdirSync(directory,{recursive:true,mode:0o700});
  writeFileSync(file(directory)+'.tmp',JSON.stringify({panels}),{mode:0o600});renameSync(file(directory)+'.tmp',file(directory));
}
/** The fixture set's chosen panel keys, or null when it shows all panels. */
export function readFixturePanels(directory){
  try{const panels=JSON.parse(readFileSync(file(directory),'utf8')).panels;return Array.isArray(panels)?panels.filter(key=>typeof key==='string'):null;}catch{return null;}
}
