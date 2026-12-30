// The API requests each payment flow sends, in order, with their default
// bodies. k6 builds every request body from here, and the scenario editor
// shows and edits the same bodies, so what the console shows is what is sent.
//
// A string like "{{customer_id}}" is filled in during the run. When the whole
// value is a placeholder it keeps the value's type ("{{amount}}" becomes a
// number, "{{card}}" an object); inside a longer string it is substituted as
// text. Plain JavaScript only: k6 imports this module too.

/** Values filled in during the run. */
export const runValues={
  amount:'Payment amount from the run configuration',
  currency:'Payment currency from the run configuration',
  profile_id:"The merchant's business profile",
  session_expiry:'Session expiry in seconds',
  description:'Flow description recorded on the payment',
  customer_reference:'A unique reference for each iteration',
  customer_id:'Customer created earlier in this flow',
  payment_id:'Payment created earlier in this flow',
  client_secret:'Client secret of that payment',
  payment_token:'Token from the payment-method session confirm',
  card:'Test card for the routed connector',
  customer_acceptance:'Online acceptance with the current time',
  wallets:'Wallets configured for SDK checkout',
  return_url:'Return URL from the run configuration'
};
/**
 * Values that cannot be generated (network tokens). They are typed into the
 * request bodies during fixture creation; the fixture set stores them
 * encrypted and keeps {{name}} in the saved body in their place.
 */
export const fixtureInputs=[
  {name:'network_token',label:'Network token',secret:true},
  {name:'token_exp_month',label:'Expiry month'},
  {name:'token_exp_year',label:'Expiry year'},
  {name:'card_network',label:'Card network'},
  {name:'network_transaction_id',label:'Network transaction ID'},
  {name:'token_cryptogram',label:'Token cryptogram',secret:true},
  {name:'eci',label:'ECI'}
];
const inputByName=new Map(fixtureInputs.map(input=>[input.name,input]));
export const isFixtureInput=name=>inputByName.has(name);
for(const input of fixtureInputs)runValues[input.name]=`${input.label}, saved with the fixture set`;
const placeholder=/\{\{([a-z_]+)\}\}/g;
const whole=/^\{\{([a-z_]+)\}\}$/;

const customerCreate={id:'customer_create',method:'POST',service:'pm',path:'/customers',
  body:{merchant_reference_id:'{{customer_reference}}',name:'Loadtest User',phone:'6168205362',email:'{{customer_reference}}@example.com',phone_country_code:'+1'}};
const sessionCreate=(customer,storage)=>({id:'pm_session_create',method:'POST',service:'pm',path:'/payment-method-sessions',
  body:{...(customer?{customer_id:'{{customer_id}}'}:{}),expires_in:'{{session_expiry}}',storage_type:storage},
  keep:customer?['customer_id']:[]});
const paymentCreate=(customer,futureUsage)=>({id:'payment_create',method:'POST',service:'router',path:'/payments',
  body:{amount:'{{amount}}',currency:'{{currency}}',confirm:false,capture_method:'automatic',profile_id:'{{profile_id}}',session_expiry:'{{session_expiry}}',description:'{{description}}',
    ...(customer?{customer_id:'{{customer_id}}'}:{}),...(futureUsage?{setup_future_usage:futureUsage}:{})},
  keep:['confirm',...(customer?['customer_id']:[])]});
const sessionConfirm=acceptance=>({id:'pm_session_confirm',method:'POST',service:'pm',path:'/payment-method-sessions/{id}/confirm',
  body:{payment_method_data:{card:'{{card}}'},payment_method_type:'card',payment_method_subtype:'credit',...(acceptance?{customer_acceptance:'{{customer_acceptance}}'}:{})}});
const tokenConfirm=futureUsage=>({id:'payment_confirm',method:'POST',service:'router',path:'/payments/{payment_id}/confirm',measured:true,
  body:{payment_token:'{{payment_token}}',payment_method:'card',payment_method_type:'credit',...(futureUsage?{setup_future_usage:futureUsage,customer_acceptance:'{{customer_acceptance}}'}:{})},
  keep:['payment_token']});
const sdkCalls=[
  {id:'payment_method_list',method:'GET',service:'router',path:'/payments/{payment_id}/client',body:null},
  {id:'session',method:'POST',service:'router',path:'/payments/session_tokens',body:{payment_id:'{{payment_id}}',client_secret:'{{client_secret}}',wallets:'{{wallets}}'},keep:['payment_id','client_secret']},
  {id:'eligibility',method:'POST',service:'router',path:'/payments/{payment_id}/eligibility',body:{payment_method_type:'card',payment_method_subtype:'credit',payment_method_data:{card:'{{card}}'}}}
];
const saveCard=(futureUsage,storage)=>[customerCreate,sessionCreate(true,storage),paymentCreate(true,futureUsage),sessionConfirm(true),tokenConfirm(futureUsage)];

// Empty fields typed in during fixture creation: {path in the body: fixture input name}.
const entered=(prefix,names,defaults={})=>({body:Object.fromEntries(names.map(name=>[name,defaults[name]??''])),inputs:Object.fromEntries(names.map(name=>[`${prefix}.${name}`,name]))});
// Test values from the Worldpay RAFT guide, pre-filled so a network-token flow runs
// without typing. They stay editable; a cryptogram and ECI are entered per test.
const raftTestToken={network_token:'4242424242424242',token_exp_month:'11',token_exp_year:'2050',card_network:'Visa',network_transaction_id:'016153570198200'};
const mitData=entered('recurring_details.data',['network_token','token_exp_month','token_exp_year','card_network','network_transaction_id'],raftTestToken);
const {network_transaction_id:_ntid,...raftCitToken}=raftTestToken;
const citToken=entered('payment_method_data.network_token',['network_token','token_exp_month','token_exp_year','token_cryptogram','card_network','eci'],raftCitToken);
const flows={
  guest:[sessionCreate(false,'volatile'),paymentCreate(false,null),sessionConfirm(false),tokenConfirm(null)],
  cit_on_session:saveCard('on_session','persistent'),
  cit_off_session:saveCard('off_session','persistent'),
  ptv_on_session:saveCard('on_session','volatile'),
  ptv_off_session:saveCard('off_session','volatile'),
  sdk_checkout:[sessionCreate(false,'volatile'),paymentCreate(false,null),...sdkCalls,sessionConfirm(false),tokenConfirm(null)],
  // Network-token values are typed into these bodies during fixture creation.
  nt_mit_ntid:[customerCreate,{id:'payment_confirm',method:'POST',service:'router',path:'/payments',measured:true,
    body:{amount:'{{amount}}',currency:'{{currency}}',confirm:true,capture_method:'automatic',profile_id:'{{profile_id}}',session_expiry:'{{session_expiry}}',description:'{{description}}',
      customer_id:'{{customer_id}}',off_session:true,
      // Routing picks the connector from these; without them no connector is eligible.
      payment_method:'network_token',payment_method_type:'network_token',
      recurring_details:{type:'network_transaction_id_and_network_token_details',data:mitData.body},
      return_url:'{{return_url}}'},
    keep:['confirm','off_session','customer_id','payment_method','payment_method_type','recurring_details.type'],inputs:mitData.inputs}],
  nt_cit_cryptogram:[paymentCreate(false,null),{id:'payment_confirm',method:'POST',service:'router',path:'/payments/{payment_id}/confirm',measured:true,
    body:{payment_method:'network_token',payment_method_data:{network_token:citToken.body}},
    keep:['payment_method'],inputs:citToken.inputs}]
};

const clone=value=>value==null?value:JSON.parse(JSON.stringify(value));
/** Requests a flow type sends, in order; null when the flow is not built from templates. */
export function flowSteps(type){return flows[type]?flows[type].map(step=>({keep:[],inputs:{},...clone(step)})):null;}
export const hasRequestTemplates=type=>Boolean(flows[type]);
const stepOf=(type,id)=>flows[type]?.find(step=>step.id===id)||null;

export function getPath(object,path){return path.split('.').reduce((value,key)=>value==null?undefined:value[key],object);}
export function setPath(object,path,value){const keys=path.split('.'),last=keys.pop();let target=object;for(const key of keys){if(target[key]==null||typeof target[key]!=='object')target[key]={};target=target[key];}target[last]=value;}

/** The body this flow sends for a step: its edit if there is one, otherwise the default. */
export function stepBody(flow,id){
  const edited=flow?.requests?.[id];
  return edited!==undefined?clone(edited):clone(stepOf(flow?.scenario,id)?.body);
}

/** Fills placeholders with run values. Unknown placeholders are left as written. */
export function renderBody(template,values){
  const visit=value=>{
    if(typeof value==='string'){
      const only=value.match(whole);
      if(only)return values[only[1]]!==undefined?values[only[1]]:value;
      return value.includes('{{')?value.replace(placeholder,(text,name)=>values[name]!==undefined?String(values[name]):text):value;
    }
    if(Array.isArray(value))return value.map(visit);
    if(value&&typeof value==='object'){const out={};for(const key of Object.keys(value))out[key]=visit(value[key]);return out;}
    return value;
  };
  return visit(template);
}

const blank=value=>value==null||String(value).trim()==='';
export const editedSteps=flow=>Object.keys(flow?.requests||{}).filter(id=>stepOf(flow.scenario,id));
/** Fields typed in during fixture creation, as [{step, path, name, label, secret}]. */
export const flowInputPaths=type=>(flows[type]||[]).flatMap(step=>Object.entries(step.inputs||{}).map(([path,name])=>({step:step.id,path,...inputByName.get(name)})));
/** Fixture inputs a flow type needs, in fixtureInputs order. */
export const flowFixtureInputs=type=>{const used=new Set(flowInputPaths(type).map(input=>input.name));return fixtureInputs.filter(input=>used.has(input.name));};
// A field holds a value once it is neither empty nor its own placeholder.
const entry=(value,name)=>blank(value)||value===`{{${name}}}`?null:String(value).trim();
/** Fields still to fill in for one flow, as [{step, path, name, label}]. */
export const missingInputs=flow=>flowInputPaths(flow?.scenario).filter(input=>entry(getPath(stepBody(flow,input.step),input.path),input.name)==null);
/**
 * Moves typed-in values out of a flow's bodies: returns the edits with
 * {{name}} in their place, the values, and the fields left empty.
 */
export function takeFixtureInputs(flow){
  const requests=clone(flow.requests||{}),values={},missing=[];
  for(const input of flowInputPaths(flow.scenario)){
    const body=requests[input.step]??stepBody(flow,input.step),value=entry(getPath(body,input.path),input.name);
    if(value==null){missing.push(input);continue;}
    values[input.name]=value;setPath(body,input.path,`{{${input.name}}}`);requests[input.step]=body;
  }
  return {requests:Object.keys(requests).length?requests:undefined,values,missing};
}

const equal=(left,right)=>JSON.stringify(left)===JSON.stringify(right);
const maxBodyBytes=32768;
/**
 * Checks a flow's request edits before saving and returns the edits to keep:
 * only known steps with a body, and only bodies that differ from the default.
 * Fields that link one request to the next must keep their default value.
 */
export function validateFlowRequests(flow,label=flow?.name){
  const requests=flow?.requests;
  if(requests==null)return undefined;
  if(typeof requests!=='object'||Array.isArray(requests))throw new Error(`${label}: requests must be an object`);
  const kept={};
  for(const [id,body] of Object.entries(requests)){
    const step=stepOf(flow.scenario,id);
    if(!step||step.body==null)continue; // Left over from a different flow type.
    if(!body||typeof body!=='object'||Array.isArray(body))throw new Error(`${label} · ${step.method} ${step.path}: the body must be a JSON object`);
    if(JSON.stringify(body).length>maxBodyBytes)throw new Error(`${label} · ${step.method} ${step.path}: the body is larger than 32 KB`);
    for(const path of step.keep||[])if(!equal(getPath(body,path),getPath(step.body,path)))throw new Error(`${label} · ${step.method} ${step.path}: keep ${path} as ${JSON.stringify(getPath(step.body,path))}; this flow depends on it`);
    for(const match of JSON.stringify(body).matchAll(placeholder))if(!(match[1] in runValues))throw new Error(`${label} · ${step.method} ${step.path}: {{${match[1]}}} is not a run value`);
    if(!equal(body,step.body))kept[id]=body;
  }
  return Object.keys(kept).length?kept:undefined;
}
