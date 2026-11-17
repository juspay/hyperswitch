use crate::common::TestApp;

#[actix_web::test]
async fn health_check_works() {
    let app = TestApp::new().await;
    let response = app.client.get(app.url("/health")).send().await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.text().await.unwrap(), "OK");
}

#[actix_web::test]
async fn health_check_with_wrong_method_returns_405() {
    let app = TestApp::new().await;
    let response = app.client.post(app.url("/health")).send().await.unwrap();
    assert_eq!(response.status(), 405);
    let body = response.text().await.unwrap();
    assert!(body.contains("IR_03"), "unexpected body: {body}");
}

#[actix_web::test]
async fn unknown_route_returns_404() {
    let app = TestApp::new().await;
    let response = app.client.get(app.url("/unknown")).send().await.unwrap();
    assert_eq!(response.status(), 404);
    let body = response.text().await.unwrap();
    assert!(body.contains("IR_02"), "unexpected body: {body}");
}
