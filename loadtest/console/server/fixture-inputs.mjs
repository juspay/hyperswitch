import {mkdirSync,readFileSync,writeFileSync,renameSync} from 'node:fs';
import path from 'node:path';
import {connectorSecretStore} from './connector-fixtures.mjs';
import {validateFlowRequests,takeFixtureInputs,flowFixtureInputs,flowSteps} from '../src/flow-requests.mjs';
import {flowLabel} from '../src/flow-catalog.mjs';
import {HttpError} from './errors.mjs';

// Request bodies are edited during fixture creation and belong to the fixture set:
// - fixture-requests.json: the edits by flow name. Values typed into them that
//   cannot be generated (network tokens) are replaced with {{name}} placeholders;
// - fixture-inputs.json: a reference to those values, encrypted with the
//   connector credentials, and their names by flow name.
const requestsFile=directory=>path.join(directory,'fixture-requests.json');
const inputsFile=directory=>path.join(directory,'fixture-inputs.json');
const maxRequestsBytes=262144;
const writeJson=(file,value)=>{mkdirSync(path.dirname(file),{recursive:true,mode:0o700});writeFileSync(file+'.tmp',JSON.stringify(value),{mode:0o600});renameSync(file+'.tmp',file);};
const readJson=(file,fallback)=>{try{return JSON.parse(readFileSync(file,'utf8'));}catch{return fallback;}};

/**
 * Checks the request edits ({flow name: {step: body}}) entered with the
 * fixtures. Returns the edits to save and the typed-in values, by flow name.
 * Flows with traffic must have every input field filled in.
 */
export function prepareFixtureRequests(scenarios,input={}){
  input??={};
  if(typeof input!=='object'||Array.isArray(input))throw new HttpError(400,'Request edits must be an object');
  if(JSON.stringify(input).length>maxRequestsBytes)throw new HttpError(400,'Request edits are larger than 256 KB');
  const requests={},inputs={},empty=[];
  for(const flow of scenarios){
    let edits;
    try{edits=validateFlowRequests({...flow,requests:input[flow.name]},flowLabel(flow.scenario));}catch(error){throw new HttpError(400,error.message);}
    const taken=takeFixtureInputs({...flow,requests:edits});
    if(taken.missing.length&&Number(flow.weight)>0){
      const step=flowSteps(flow.scenario).find(s=>s.id===taken.missing[0].step);
      empty.push(`${taken.missing.map(m=>m.name).join(', ')} in ${flowLabel(flow.scenario)} · ${step.method} ${step.path}`);
    }
    if(taken.requests)requests[flow.name]=taken.requests;
    if(Object.keys(taken.values).length)inputs[flow.name]=taken.values;
  }
  if(empty.length)throw new HttpError(400,`Fill in ${empty.join('; ')} under Requests`);
  return {requests,inputs};
}

/** Saves a fixture set's request edits, and its typed-in values encrypted. */
export function saveFixtureRequests(directory,{requests,inputs},root){
  writeJson(requestsFile(directory),requests);
  const names=Object.fromEntries(Object.entries(inputs).map(([flow,values])=>[flow,Object.keys(values)]));
  writeJson(inputsFile(directory),Object.keys(inputs).length?{ref:connectorSecretStore(root).put(inputs),names}:{names});
}

export const fixtureRequests=directory=>readJson(requestsFile(directory),{});
/** Names of the values a fixture set holds, by flow name, without decrypting them. */
export const fixtureInputNames=directory=>readJson(inputsFile(directory),{}).names||{};

/** The fixture set's values for k6 by flow name, or null when it has none. */
export function readFixtureInputs(directory,root){
  const saved=readJson(inputsFile(directory),null);
  if(!saved?.ref)return null;
  try{return connectorSecretStore(root).get(String(saved.ref));}catch{throw new Error('The fixture set\'s network-token values could not be read; create fixtures again');}
}

/** Blocks a run whose fixture set lacks values a flow with traffic needs. */
export function assertFixtureInputs(scenarios,directory){
  const held=fixtureInputNames(directory);
  for(const flow of scenarios.filter(flow=>Number(flow.weight)>0)){
    const have=new Set(held[flow.name]||[]),missing=flowFixtureInputs(flow.scenario).filter(input=>!have.has(input.name));
    if(missing.length)throw new HttpError(409,`This fixture set has no network-token values for ${flowLabel(flow.scenario)}. Create fixtures for this scenario and fill them in under Requests.`);
  }
}

/** The scenario's flows with the fixture set's request edits; flows without edits send the defaults. */
export function withFixtureRequests(scenarios,directory){
  const saved=fixtureRequests(directory);
  return scenarios.map(({requests:_scenarioEdits,...flow})=>{
    const requests=validateFlowRequests({...flow,requests:saved[flow.name]});
    return requests?{...flow,requests}:flow;
  });
}
